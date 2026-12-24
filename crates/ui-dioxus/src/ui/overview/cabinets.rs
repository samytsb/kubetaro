//! "Où ils sont": the cabinets seen from the front, one cell per Node, in the seats of the
//! snapshot. The colour of a cell is its share of failing Pods; a Node that is
//! not ready is an empty outline, a cordoned one stands between two amber brackets, so
//! that neither is a colour alone (O1, O2 of `docs/behaviour.md`).
//!
//! The snapshot is read, never laid out again: a cell is a seat of
//! [`FleetSnapshot::cabinets`], so that a Node keeps its place while it exists (O2).

use dioxus::prelude::*;
use kd_api::detail::DetailTab;
use kd_api::fleet::{Cabinet, FleetPlan, FleetSnapshot, Seat};
use kd_api::view::SortColumn;
use kd_api::{Kind, ObjectKey};
use kd_catalog::overview::keys as ov;
use kd_catalog::room::keys;

use super::super::View;
use super::page::{
    Page, counted, go, leave, node_state, of_seat, opens, pods_word, point, unavailable, zone_name,
};
use super::table::Table;
use super::{cell, keep};
use crate::overview::deck::{Rect, WindowClass};
use crate::overview::lead::{Path, round1};
use crate::overview::marks::Mark;
use crate::overview::{Entry, Stop, Target, kinds};
use crate::text::{Weight, display_safe, middle_truncate, ui_text_width};

/// "3 failing", the words of the failing Pods of a Node or a zone: a cell has no room for
/// "Pods".
const ZONE_FAILING: &str = "kinds.cluster.node_pods_failing";

/// The widest a cell gets: one Node does not fill the column.
const WIDEST: f64 = 160.0;

/// Where every cell is, in the box of the chart, on whole pixels.
#[derive(Debug, Clone, PartialEq)]
struct Front {
    /// The cell of each seat; `None`: a blank panel, or a seat of no cabinet.
    cells: Vec<Option<(f64, f64)>>,
    /// The size of a cell.
    cell: (f64, f64),
    /// A cabinet stands alone, with a frame of its own: its cells may have a name. In a large
    /// cluster those of a zone are one body.
    apart: bool,
    /// The left edge and the width of each zone.
    zones: Vec<(f64, f64)>,
    /// The foot of the last cabinet.
    height: f64,
    /// The bodies of the cabinets.
    bodies: String,
    /// The panels without a Node.
    blanks: String,
    /// Their upper edges.
    tops: String,
    /// Their feet.
    feet: String,
}

/// The words a cell has room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Words {
    /// None: the name is in the tip.
    None,
    /// The name and the Pods on one line.
    Line,
    /// The name over the Pods and the failures.
    Two,
}

/// The measures of a front for so many rows of cabinets.
#[derive(Debug, Clone, Copy)]
struct Fit {
    rows: usize,
    /// The width of a cell with the space after it, and that of a zone.
    cell: f64,
    zone: f64,
    /// The height of a level.
    level: f64,
}

impl Front {
    /// The front of the cabinets of `fleet` in a box of `width` by `height`: a block of
    /// cabinets for each zone, spread over the width, and every cell of one size.
    fn of(fleet: &FleetSnapshot, size: WindowClass, width: f64, height: f64) -> Front {
        let apart = fleet.plan != FleetPlan::Large;
        let zones = fleet.zones.len().max(1);
        // The names of the zones stand over their cabinets.
        let top = if fleet.zoned {
            size.pick(17.0, 19.0)
        } else {
            3.0
        };
        // The frame of a cabinet, what is between two, between two of its cells and two levels.
        let (frame, between, beside, under) = if apart {
            (3.0, 5.0, 0.0, 2.0)
        } else {
            (2.0, 0.0, 1.0, 1.0)
        };
        let others = zones as f64 - 1.0;
        let aisle = if apart { 16.0_f64 } else { 12.0 };
        let aisle = aisle.min((width * 0.3 / others.max(1.0)).floor());
        let of_zone = |zone: usize| -> Vec<&Cabinet> {
            let cabinets = fleet.cabinets.iter();
            cabinets
                .filter(|cabinet| usize::from(cabinet.zone) == zone)
                .collect()
        };
        let groups: Vec<Vec<&Cabinet>> = (0..zones).map(of_zone).collect();
        let largest = groups.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let sizes = fleet.cabinets.iter().map(|cabinet| cabinet.size);
        let levels = f64::from(sizes.max().unwrap_or(1).max(1));
        let room = ((width - aisle * others) / zones as f64).floor();
        // A row of cabinets has its feet under it, then a space.
        let (feet, gap) = (4.0, 8.0);
        let fit = |rows: usize| {
            let most = largest.div_ceil(rows) as f64;
            let count = rows as f64;
            let cell = if apart {
                ((room - between * (most - 1.0)) / most).floor() - 2.0 * frame
            } else {
                ((room - 2.0 * frame + beside) / most).floor()
            };
            let cell = cell.clamp(beside + 1.0, WIDEST + beside);
            let zone = if apart {
                most * (cell + 2.0 * frame) + (most - 1.0) * between
            } else {
                2.0 * frame + most * cell - beside
            };
            let free = height - top - gap * (count - 1.0);
            let level = ((free / count - under - 1.0 - feet) / levels).floor();
            Fit {
                rows,
                cell,
                zone,
                level: level.max(under + 1.0),
            }
        };
        // One row, unless its cells are too narrow to be pointed at.
        let fits = |fit: &Fit| fit.cell - beside >= 5.0 && fit.zone >= 22.0 && fit.level >= 4.0;
        let widest = |fits: Vec<Fit>| {
            let tall = fits.into_iter().filter(|fit| fit.level >= 4.0);
            tall.max_by(|left, right| left.cell.total_cmp(&right.cell))
        };
        let Fit {
            rows,
            cell,
            zone: wide,
            level,
        } = (1..=4)
            .map(fit)
            .find(fits)
            .or_else(|| widest((1..=4).map(fit).collect()))
            .unwrap_or_else(|| fit(1));
        let columns = largest.div_ceil(rows).max(1);
        let body = levels * level + under + 1.0;
        let (mut bodies, mut blanks) = (Path::default(), Path::default());
        let (mut tops, mut under_them) = (Path::default(), Path::default());
        let mut cells = vec![None; fleet.seats.len()];
        let mut places = Vec::new();
        let size = (cell - beside, level - under);
        for (zone, group) in groups.iter().enumerate() {
            let left = (zone as f64 * (width - wide).max(0.0) / others.max(1.0)).round();
            places.push((left, wide));
            for (row, line) in group.chunks(columns).enumerate() {
                let y = top + row as f64 * (body + feet + gap);
                let mut stand = |x: f64, w: f64| {
                    rect(&mut bodies, x, y, w, body);
                    tops.start(x, y).across(x + w);
                    let mut foot = x + 3.0;
                    while foot < x + w - 2.0 {
                        rect(&mut under_them, foot, y + body + 1.0, 2.0, 2.0);
                        foot += 6.0;
                    }
                };
                let count = line.len() as f64;
                if !apart {
                    stand(left, 2.0 * frame + count * cell - beside);
                }
                for (index, cabinet) in line.iter().enumerate() {
                    let index = index as f64;
                    let x = if apart {
                        let x = left + index * (cell + 2.0 * frame + between);
                        stand(x, cell + 2.0 * frame);
                        x + frame
                    } else {
                        left + frame + index * cell
                    };
                    for at in 0..cabinet.size {
                        let place = (x, y + under + 1.0 + f64::from(at) * level);
                        let seat = usize::from(cabinet.first) + usize::from(at);
                        if fleet.seats.get(seat).is_some_and(Option::is_some) {
                            cells[seat] = Some(place);
                        } else {
                            rect(&mut blanks, place.0, place.1, size.0, size.1);
                        }
                    }
                }
            }
        }
        Front {
            cells,
            cell: size,
            apart,
            zones: places,
            height: top + rows as f64 * (body + feet) + (rows as f64 - 1.0) * gap,
            bodies: bodies.into_text(),
            blanks: blanks.into_text(),
            tops: tops.into_text(),
            feet: under_them.into_text(),
        }
    }

    fn words(&self) -> Words {
        let (width, height) = self.cell;
        if height >= 27.0 && width >= 98.0 {
            Words::Two
        } else if height >= 10.5 && width >= 43.0 {
            Words::Line
        } else {
            Words::None
        }
    }

    /// The seat under a point, or the nearest one when the point is between two.
    fn seat_at(&self, x: f64, y: f64) -> Option<Seat> {
        let (width, height) = self.cell;
        let far = |(cx, cy): (f64, f64)| {
            let dx = (cx - x).max(x - cx - width).max(0.0);
            let dy = (cy - y).max(y - cy - height).max(0.0);
            dx * dx + dy * dy
        };
        let cells = self.cells.iter().enumerate();
        let near = cells.filter_map(|(seat, cell)| Some((seat, far((*cell)?))));
        let (seat, distance) = near.min_by(|left, right| left.1.total_cmp(&right.1))?;
        (distance <= 60.0).then(|| Seat::try_from(seat).ok())?
    }
}

fn rect(path: &mut Path, x: f64, y: f64, width: f64, height: f64) {
    path.start(x, y)
        .across(x + width)
        .down(y + height)
        .across(x)
        .close();
}

/// How a cell is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
    /// 0: nothing fails; 1 to 4: the share of the failing Pods; 5: none of its Pods is of
    /// the namespace marked.
    heat: u8,
    /// Not ready now, and at the moment marked.
    down: bool,
    /// Cordoned.
    shut: bool,
}

/// The look of every seat.
fn looks(page: &Page<'_>, fleet: &FleetSnapshot) -> Vec<Look> {
    let share = |failing: u32, pods: u16| f64::from(failing) / f64::from(pods.max(1));
    let worst = fleet
        .seats
        .iter()
        .flatten()
        .map(|node| share(u32::from(node.failing), node.pods))
        .fold(0.01, f64::max);
    let namespace = page.mark.namespace.as_ref().and_then(|name| {
        let found = fleet.namespaces.iter().position(|of| of.name == *name);
        found.and_then(|index| u16::try_from(index).ok())
    });
    let looks = fleet.seats.iter().enumerate().map(|(seat, node)| {
        let Some(node) = node.as_deref() else {
            return Look {
                heat: 0,
                down: false,
                shut: false,
            };
        };
        let count = page.tally.seats.get(seat).copied().unwrap_or(0);
        let away = namespace.is_some_and(|index| node.namespaces.binary_search(&index).is_err());
        let heat = if count > 0 {
            (share(count, node.pods) / worst * 4.0)
                .round()
                .clamp(1.0, 4.0) as u8
        } else if away {
            5
        } else {
            0
        };
        // A Node that went down after the moment marked was up then.
        let later = page
            .moment
            .is_some_and(|at| node.not_ready_since.is_some_and(|since| since > at.end));
        Look {
            heat,
            down: node.ready == Some(false) && !later,
            shut: node.cordoned,
        }
    });
    looks.collect()
}

/// The chart, in the first column of the second row.
pub(super) fn render(page: &Page<'_>) -> Element {
    let Some(fleet) = page.fleet else {
        return rsx! {};
    };
    let deck = page.deck;
    let Rect { x, y, w, h } = cell(page, 0);
    let room = deck.body() - deck.size.pick(2.0, 6.0);
    let front = Front::of(fleet, deck.size, f64::from(w), f64::from(room));
    let looks = looks(page, fleet);
    let class = page.stop_class("deck-cabs", Stop::Cabinets);
    let label = page.catalog().text(keys::CABINETS);
    let (moving, clicked) = (page.view.clone(), page.view.clone());
    let (under, picked) = (front.clone(), front.clone());
    let height = front.height;
    rsx! {
        section { id: Stop::Cabinets.id(), class: "{class}", role: "group", tabindex: "-1", "aria-label": "{label}",
            left: "{x}px", top: "{y}px", width: "{w}px", height: "{h}px",
            onmounted: keep(page, Stop::Cabinets),
            {title(page, fleet)}
            div { class: "cabs-plot", height: "{height}px",
                svg { width: "{w}", height: "{height}", "aria-hidden": "true",
                    path { class: "body", d: "{front.bodies}" }
                    path { class: "blank", d: "{front.blanks}" }
                    path { class: "top", d: "{front.tops}" }
                    path { class: "feet", d: "{front.feet}" }
                    {cells(&front, &looks)}
                    {names(page, fleet, &front, &looks)}
                }
                {zones(page, fleet, &front)}
                {marked(page, fleet, &front, &looks)}
                div {
                    class: "cabs-glass",
                    onmousemove: move |event: MouseEvent| {
                        let at = event.element_coordinates();
                        let mark = under.seat_at(at.x, at.y).map_or_else(Mark::default, of_seat);
                        point(&moving, mark);
                    },
                    onmouseleave: leave(page.view),
                    onclick: move |event: MouseEvent| {
                        let at = event.element_coordinates();
                        let seat = picked.seat_at(at.x, at.y);
                        if let Some(target) = seat.and_then(|seat| node_target(&clicked, seat)) {
                            go(&clicked, target);
                        }
                    },
                }
                {tip(page, &front)}
            }
        }
    }
}

/// The detail of the Node at `seat`.
fn node_target(view: &View, seat: Seat) -> Option<Target> {
    let node = view.frame.fleet.node(seat)?;
    let key = ObjectKey::cluster(Kind::Resource(kinds::nodes()), &node.name);
    let list = crate::palette::list_screen(&key, &view.frame.kinds);
    Some(Target::Detail(key, DetailTab::Overview, list))
}

/// "493 Nodes prêts sur 500", and what the two shapes mean. The count has a history; the
/// shapes do not.
fn title(page: &Page<'_>, fleet: &FleetSnapshot) -> Element {
    let catalog = page.catalog();
    let nodes = || fleet.seats.iter().flatten();
    let known = nodes().any(|node| node.ready.is_some());
    let ready = |node: &&std::sync::Arc<kd_api::fleet::FleetNode>| {
        node.ready == Some(true) && !node.cordoned
    };
    let total = nodes().count() as u32;
    let figures = match page.moment {
        Some(at) => page
            .series
            .and_then(|series| series.buckets.get(at.index))
            .and_then(|bucket| {
                Some((
                    bucket.nodes_total? - unavailable(bucket)?,
                    bucket.nodes_total?,
                ))
            }),
        None => known.then(|| (nodes().filter(ready).count() as u32, total)),
    };
    let text = match figures {
        Some((ready, total)) => {
            let total = catalog.count(u64::from(total));
            let ready = u64::from(ready);
            (
                catalog.text_count(keys::NODES_READY, ready, &[("total", &total)]),
                catalog.count(ready),
            )
        }
        // Known by their Pods only, or a moment when nobody counted.
        None => (catalog.text(keys::CABINETS), String::new()),
    };
    let count = |of: fn(&kd_api::fleet::FleetNode) -> bool| nodes().filter(|node| of(node)).count();
    let down = count(|node| node.ready == Some(false));
    let shut = count(|node| node.cordoned);
    let live = page.moment.is_none();
    let key = |name: &str, count: usize| {
        (live && count > 0)
            .then(|| format!("{} {}", catalog.count(count as u64), catalog.text(name)))
    };
    let numbers = [down, shut].map(|count| catalog.count(count as u64));
    let down = key(ov::NODE_NOT_READY, down);
    let shut = key(ov::NODE_SCHEDULING_DISABLED, shut);
    // The shapes have their words beside them, or in their tooltips when the column is
    // narrow: the line never leaves the window. 24 px is a shape and its gaps.
    let size = page.deck.size;
    let keys: f64 = [&down, &shut]
        .into_iter()
        .flatten()
        .map(|text| small_width(text, size.pick(11.5, 12.0)) + 24.0 + 8.0)
        .sum();
    let words = ui_text_width(&text.0, size.pick(12.5, 13.5), Weight::Regular) * 0.9;
    // The number is larger than the words.
    let whole = words + size.pick(10.0, 14.0) + keys <= f64::from(page.deck.columns[0].1);
    let [down_said, shut_said] =
        [&down, &shut].map(|text| (!whole).then(|| text.clone()).flatten());
    let [down_number, shut_number] = numbers;
    let down = down.map(|text| if whole { text } else { down_number });
    let shut = shut.map(|text| if whole { text } else { shut_number });
    let opens_nodes = Target::Kind {
        kind: kinds::nodes(),
        namespace: None,
    };
    rsx! {
        h3 { class: "f-secondary",
            button { class: "head-link", r#type: "button", onclick: opens(page.view, opens_nodes),
                {counted(&text.0, &text.1)}
            }
            span { class: "keys",
                if let Some(down) = down {
                    span { title: down_said,
                        svg { width: "15", height: "9", view_box: "0 0 15 9", "aria-hidden": "true",
                            rect { class: "hole", x: ".7", y: "1.2", width: "13.6", height: "6.6" }
                        }
                        "{down}"
                    }
                }
                if let Some(shut) = shut {
                    span { title: shut_said,
                        svg { width: "15", height: "9", view_box: "0 0 15 9", "aria-hidden": "true",
                            path { class: "calm-bar", d: "M4 4.5h7" }
                            path { class: "bracket", d: "M1.4 .8v7.4M13.6 .8v7.4" }
                        }
                        "{shut}"
                    }
                }
            }
        }
    }
}

/// The cells, one path per colour.
fn cells(front: &Front, looks: &[Look]) -> Element {
    let named = front.words() != Words::None;
    let (width, height) = front.cell;
    let mut grounds: [Path; 6] = Default::default();
    let (mut lit, mut brackets) = (Path::default(), Path::default());
    let mut holes = Vec::new();
    for (seat, (cell, look)) in front.cells.iter().zip(looks).enumerate() {
        let Some((x, y)) = *cell else {
            continue;
        };
        if look.down {
            holes.push((seat, x, y));
            continue;
        }
        rect(&mut grounds[usize::from(look.heat)], x, y, width, height);
        if (1..5).contains(&look.heat) {
            let edge = if front.apart {
                3.0
            } else {
                2.0_f64.min(width * 0.3)
            };
            rect(&mut lit, x, y, edge, height);
        }
        if look.shut {
            brackets.start(x + 0.8, y).down(y + height);
            brackets.start(x + width - 0.8, y).down(y + height);
        }
    }
    let holes = holes.into_iter().map(|(seat, x, y)| {
        let (left, wide) = (x + 0.6, width - 1.2);
        let (top, tall) = (y + 0.6, height - 1.2);
        rsx! {
            rect { key: "{seat}", class: "hole", x: "{left}", y: "{top}", width: "{wide}", height: "{tall}" }
        }
    });
    let kind = if named { "cells named" } else { "cells" };
    let grounds = grounds.into_iter().enumerate().map(|(heat, path)| {
        let d = path.into_text();
        rsx! {
            path { key: "{heat}", class: "heat-{heat}", d: "{d}" }
        }
    });
    let (lit, brackets) = (lit.into_text(), brackets.into_text());
    rsx! {
        g { class: "{kind}",
            {grounds}
            path { class: "lit", d: "{lit}" }
            path { class: "bracket", d: "{brackets}" }
            {holes}
        }
    }
}

/// The name of each Node in its cell, when the cells are large enough.
fn names(page: &Page<'_>, fleet: &FleetSnapshot, front: &Front, looks: &[Look]) -> Element {
    let words = front.words();
    if words == Words::None {
        return rsx! {};
    }
    let catalog = page.catalog();
    let (width, height) = front.cell;
    let shared = shared_start(fleet.seats.iter().flatten().map(|node| node.name.as_ref()));
    let font = page.deck.size.pick(11.0, 12.0);
    let down = catalog.text(ov::NODE_NOT_READY);
    let names = fleet.seats.iter().enumerate().filter_map(|(seat, node)| {
        let node = node.as_deref()?;
        let (x, y) = (*front.cells.get(seat)?)?;
        let look = looks.get(seat)?;
        let (left, right) = (round1(x + 9.0), round1(x + width - 7.0));
        let places = node
            .allocatable
            .pods
            .map(|places| format!("/{}", catalog.count(u64::from(places))))
            .unwrap_or_default();
        // The Pods of a Node are not known when none may be read.
        let (pods, places) = if page.unread {
            (String::new(), String::new())
        } else {
            (catalog.count(u64::from(node.pods)), places)
        };
        let failing = page.tally.seat(seat as Seat);
        let whole = display_safe(&node.name).into_owned();
        Some(if words == Words::Two {
            let letters = ((width - 17.0) / (0.53 * (font + 1.0))).max(6.0) as usize;
            let name = middle_truncate(&whole, letters);
            let word = if width >= 150.0 && !pods.is_empty() {
                format!(" {}", pods_word(catalog))
            } else {
                String::new()
            };
            let state = if look.down {
                down.clone()
            } else if failing > 0 {
                let text = catalog.text_count(keys::FAILING_PODS, u64::from(failing), &[]);
                if width >= 200.0 {
                    text
                } else {
                    catalog.text_count(ZONE_FAILING, u64::from(failing), &[])
                }
            } else {
                String::new()
            };
            // The places give way before the two texts touch: they are in the tip.
            let taken = |pods: &str| small_width(pods, font) + small_width(&state, font) + 6.0;
            let mut places = format!("{pods}{places}{word}");
            if !state.is_empty() && taken(&places) > right - left {
                places = pods;
            }
            let (first, second) = (
                round1(y + height / 2.0 - 3.0),
                round1(y + height / 2.0 + 12.0),
            );
            rsx! {
                g { key: "{seat}",
                    text { class: "node", x: "{left}", y: "{first}", "{name}" }
                    text { x: "{left}", y: "{second}", "{places}" }
                    text { x: "{right}", y: "{second}", "text-anchor": "end", "{state}" }
                }
            }
        } else {
            let own = display_safe(&node.name[shared..]).into_owned();
            // The number of Pods has its place at the right, when both have room.
            let pods = if width > 55.0 { pods } else { String::new() };
            let taken = small_width(&pods, font) + if pods.is_empty() { 0.0 } else { 6.0 };
            let letters = ((right - left - taken) / (0.55 * font)).max(3.0) as usize;
            let name = middle_truncate(&own, letters);
            let line = round1(y + height / 2.0 + if font > 11.5 { 4.0 } else { 3.7 });
            let places = if width > 86.0 { places } else { String::new() };
            rsx! {
                g { key: "{seat}",
                    text { class: "node", x: "{left}", y: "{line}", "{name}" }
                    text { x: "{right}", y: "{line}", "text-anchor": "end", "{pods}{places}" }
                }
            }
        })
    });
    rsx! {
        g { class: if words == Words::Two { "cab-words two" } else { "cab-words" }, {names} }
    }
}

/// The width of a small text of `font` px, of a cell, of a zone or of a key: the letters are
/// narrower than those of the measure, the figures are not.
pub(super) fn small_width(text: &str, font: f64) -> f64 {
    let figures = text.chars().filter(char::is_ascii_digit).count() as f64;
    ui_text_width(text, font, Weight::Regular) * 0.86 + figures * 0.25
}

/// How many bytes every name starts with, up to a hyphen: it is left out of a small cell.
fn shared_start<'n>(mut names: impl Iterator<Item = &'n str>) -> usize {
    let Some(first) = names.next() else {
        return 0;
    };
    let mut shared = first;
    let mut many = false;
    for name in names {
        many = true;
        let same = shared
            .char_indices()
            .zip(name.chars())
            .take_while(|((_, left), right)| left == right)
            .last()
            .map_or(0, |((at, letter), _)| at + letter.len_utf8());
        shared = &shared[..same];
    }
    if many {
        shared.rfind('-').map_or(0, |at| at + 1)
    } else {
        0
    }
}

/// The name of each zone and its count of failing Pods, over its cabinets.
fn zones(page: &Page<'_>, fleet: &FleetSnapshot, front: &Front) -> Element {
    if !fleet.zoned {
        return rsx! {};
    }
    let shared = shared_start(fleet.zones.iter().map(|zone| zone.name.as_ref()));
    let font = page.deck.size.pick(11.5, 12.0);
    let width = |text: &str| small_width(text, font);
    let wide = front.zones.first().map_or(0.0, |(_, wide)| *wide);
    // Whole names and whole words while each zone has room for them.
    let count = |index: usize| page.tally.zones.get(index).copied().unwrap_or(0);
    let word = |index: usize| zone_words(page, index, count(index));
    let all = |fits: &dyn Fn(usize) -> bool| (0..fleet.zones.len()).all(fits);
    let name = |index: usize| zone_name(page, index as u16);
    let long = wide >= 126.0 && all(&|at| width(&name(at)) + 6.0 + width(&word(at).0) <= wide);
    // The square, its gap, and the bold number.
    let number = |at: usize| 13.0 + width(&word(at).1) * 1.12;
    let short = !long && !all(&|at| width(&name(at)) + 6.0 + number(at) <= wide);
    let names = fleet.zones.iter().zip(&front.zones).enumerate().map(|(index, (zone, (left, wide)))| {
        let count = count(index);
        let whole = name(index);
        let name = if short && zone.name.len() > shared {
            display_safe(&zone.name[shared..]).into_owned()
        } else {
            whole.clone()
        };
        let (text, number) = word(index);
        let said = say_zone(page, fleet, index);
        let class = if count > 0 { "cabs-zone f-micro hot" } else { "cabs-zone f-micro" };
        rsx! {
            p { key: "{index}", class, left: "{round1(*left)}px", width: "{round1(*wide)}px", title: "{said}",
                span { class: "cut", "{name}" }
                span {
                    if long {
                        {counted(&text, &number)}
                    } else {
                        if count > 0 {
                            i { class: "k hot" }
                        }
                        b { "{number}" }
                    }
                }
            }
        }
    });
    rsx! {
        {names}
    }
}

/// "99 en échec", "99 encore" at a moment, "aucun échec"; with the number in it.
fn zone_words(page: &Page<'_>, index: usize, count: u32) -> (String, String) {
    let catalog = page.catalog();
    let number = catalog.count(u64::from(count));
    let text = match (count, page.moment) {
        // When nothing fails anywhere, or when nobody can tell, the zones say how large they
        // are.
        (0, None) if page.flows() || page.unread => {
            let nodes = page
                .fleet
                .and_then(|fleet| fleet.zones.get(index))
                .map_or(0, |zone| zone.nodes);
            let number = catalog.count(u64::from(nodes));
            let text = catalog.text_count(keys::NODE_COUNT, u64::from(nodes), &[]);
            return (text, number);
        }
        (0, _) => return (catalog.text(keys::NONE_FAILING), "0".to_string()),
        (_, Some(_)) => catalog.text_count(keys::STILL, u64::from(count), &[]),
        _ if page.mark.trouble == Some(kd_api::fleet::PodTrouble::Pending) => {
            catalog.text_with(keys::PENDING_COUNT, &[("count", &number)])
        }
        _ => catalog.text_count(ZONE_FAILING, u64::from(count), &[]),
    };
    (text, number)
}

/// "eu-west-1a : 167 Nodes, 41 Pods en échec".
fn say_zone(page: &Page<'_>, fleet: &FleetSnapshot, index: usize) -> String {
    let catalog = page.catalog();
    let nodes = fleet.zones.get(index).map_or(0, |zone| zone.nodes);
    if page.unread {
        let nodes = catalog.text_count(keys::NODE_COUNT, u64::from(nodes), &[]);
        return format!("{}, {nodes}", zone_name(page, index as u16));
    }
    let failing = page.tally.zones.get(index).copied().unwrap_or(0);
    let values = [
        ("name", zone_name(page, index as u16)),
        ("nodes", catalog.count(u64::from(nodes))),
        ("failing", catalog.count(u64::from(failing))),
    ];
    catalog.text_with(
        keys::SAY_ZONE,
        &values
            .each_ref()
            .map(|(name, value)| (*name, value.as_str())),
    )
}

/// The cell that is marked, drawn again over the others: a ring around it, or itself twice
/// as large when it is a few pixels wide.
fn marked(page: &Page<'_>, fleet: &FleetSnapshot, front: &Front, looks: &[Look]) -> Element {
    let Some((seat, _)) = page.marked_node() else {
        return rsx! {};
    };
    let at = usize::from(seat);
    let (Some(Some((x, y))), Some(look)) = (front.cells.get(at), looks.get(at)) else {
        return rsx! {};
    };
    let (width, height) = front.cell;
    let edge: f64 = front.zones.last().map_or(0.0, |(left, wide)| left + wide);
    let (left, top, wide, tall, mut class) = if fleet.plan == FleetPlan::Large {
        let (wide, tall) = ((width * 2.2).max(17.0), (height * 2.1).max(11.0));
        let left = (x + width / 2.0 - wide / 2.0).clamp(0.0, (edge - wide).max(0.0));
        let class = format!("cabs-mark loupe heat-{}", look.heat);
        (left, y + height / 2.0 - tall / 2.0, wide, tall, class)
    } else {
        let class = "cabs-mark".to_string();
        (x - 3.0, y - 2.5, width + 6.0, height + 5.0, class)
    };
    if look.down {
        class.push_str(" down");
    }
    if look.shut {
        class.push_str(" shut");
    }
    let (left, top) = (round1(left), round1(top));
    rsx! {
        div {
            class: "{class}",
            left: "{left}px",
            top: "{top}px",
            width: "{round1(wide)}px",
            height: "{round1(tall)}px",
        }
    }
}

/// The facts of the Node that is marked, beside its cell.
fn tip(page: &Page<'_>, front: &Front) -> Element {
    let Some((seat, _)) = page.marked_node() else {
        return rsx! {};
    };
    let Some(Some((x, y))) = front.cells.get(usize::from(seat)) else {
        return rsx! {};
    };
    let lines = node_lines(page, seat);
    let Some((name, rest)) = lines.split_first() else {
        return rsx! {};
    };
    // At the right of the cell, over what is there: the first column has the room.
    let half = (front.cell.0 / 2.0 + 6.0).max(15.0) + 9.0;
    let left = round1(x + front.cell.0 / 2.0 + half);
    let top = round1(y + front.cell.1 / 2.0);
    let rest = rest.iter().enumerate().map(|(index, line)| {
        rsx! {
            p { key: "{index}", "{line}" }
        }
    });
    rsx! {
        div { class: "deck-tip f-secondary", left: "{left}px", top: "{top}px",
            b { "{name}" }
            {rest}
        }
    }
}

/// What a Node says of itself: its name, its zone and state, its Pods.
fn node_lines(page: &Page<'_>, seat: Seat) -> Vec<String> {
    let Some((fleet, node)) = page
        .fleet
        .and_then(|fleet| Some((fleet, fleet.node(seat)?)))
    else {
        return Vec::new();
    };
    let catalog = page.catalog();
    let mut lines = vec![display_safe(&node.name).into_owned()];
    let mut place = Vec::new();
    if fleet.zoned {
        place.push(zone_name(page, node.zone));
    }
    place.extend(node_state(catalog, node));
    if !place.is_empty() {
        lines.push(place.join(", "));
    }
    if page.unread {
        return lines;
    }
    let mut pods = catalog.count(u64::from(node.pods));
    if let Some(places) = node.allocatable.pods {
        pods.push_str(&format!("/{}", catalog.count(u64::from(places))));
    }
    let mut text = format!("{pods} {}", pods_word(catalog));
    if node.failing > 0 {
        text.push_str(", ");
        text.push_str(&catalog.text_count(ZONE_FAILING, u64::from(node.failing), &[]));
    }
    lines.push(text);
    lines
}

/// What the mark of the keyboard goes through: every Node in the order of the seats. It
/// starts on the one with the most failing Pods.
pub(super) fn entries(page: &Page<'_>) -> (Vec<Entry>, usize) {
    let Some(fleet) = page.fleet else {
        return (Vec::new(), 0);
    };
    let catalog = page.catalog();
    let mut entries = Vec::new();
    let (mut start, mut most) = (0, 0);
    for (seat, node) in fleet.seats.iter().enumerate() {
        let (Some(node), Ok(at)) = (node.as_deref(), Seat::try_from(seat)) else {
            continue;
        };
        let failing = page.tally.seat(at);
        if failing > most {
            (start, most) = (entries.len(), failing);
        }
        let values = [
            ("name", display_safe(&node.name).into_owned()),
            ("pods", catalog.count(u64::from(node.pods))),
            ("failing", catalog.count(u64::from(failing))),
        ];
        let values = values
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
        let say = if page.unread {
            node_lines(page, at).join(", ")
        } else {
            catalog.text_with(keys::SAY_NODE, &values)
        };
        entries.push(Entry {
            mark: of_seat(at),
            target: node_target(page.view, at),
            say,
        });
    }
    (entries, start)
}

/// Every Node with its zone, its state and its Pods.
pub(super) fn table(page: &Page<'_>) -> Option<Table> {
    let fleet = page.fleet?;
    let catalog = page.catalog();
    let unknown = || "–".to_string();
    let rows = fleet.seats.iter().enumerate().filter_map(|(seat, node)| {
        let node = node.as_deref()?;
        let failing = page.tally.seat(Seat::try_from(seat).ok()?);
        let places = node.allocatable.pods;
        let pods = catalog.count(u64::from(node.pods));
        Some(vec![
            display_safe(&node.name).into_owned(),
            zone_name(page, node.zone),
            node_state(catalog, node).unwrap_or_else(unknown),
            if page.unread {
                unknown()
            } else {
                places.map_or(pods.clone(), |places| {
                    format!("{pods}/{}", catalog.count(u64::from(places)))
                })
            },
            if page.unread {
                unknown()
            } else {
                catalog.count(u64::from(failing))
            },
        ])
    });
    Some(Table {
        stop: Stop::Cabinets,
        title: catalog.text(keys::CABINETS),
        head: vec![
            catalog.column(SortColumn::Node),
            catalog.text(keys::COL_ZONE),
            catalog.column(SortColumn::State),
            pods_word(catalog),
            catalog.text(keys::COL_FAILING),
        ],
        rows: rows.collect(),
        note: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::fleet;

    #[test]
    fn every_node_has_its_cell_inside_the_box_and_no_two_overlap() {
        // The box of the first column at 1440×900, in the smallest window with the sidebar
        // open, and in a large window.
        for (size, width, height) in [
            (WindowClass::Usual, 430.0, 130.0),
            (WindowClass::Small, 303.0, 116.0),
            (WindowClass::Usual, 867.0, 192.0),
        ] {
            for nodes in [1, 12, 40, 90, 500] {
                let snapshot = fleet::snapshot(nodes);
                let front = Front::of(&snapshot, size, width, height);
                let cells: Vec<(f64, f64)> = front.cells.iter().flatten().copied().collect();
                assert_eq!(cells.len(), nodes);
                let (wide, tall) = front.cell;
                assert!(
                    (5.0..=WIDEST).contains(&wide) && tall >= 5.0,
                    "{nodes}: {front:?}"
                );
                assert!(front.height <= height + 3.0, "{nodes}: {}", front.height);
                assert!(front.zones.iter().all(|(_, wide)| *wide >= 22.0));
                for (x, y) in &cells {
                    assert!(*x >= 0.0 && x + wide <= width, "{nodes}: {x}");
                    assert!(*y >= 0.0 && y + tall <= height, "{nodes}: {y}");
                    assert_eq!((x.fract(), y.fract()), (0.0, 0.0), "whole pixels");
                    let over =
                        |(ox, oy): &&(f64, f64)| (ox - x).abs() < wide && (oy - y).abs() < tall;
                    assert_eq!(cells.iter().filter(over).count(), 1, "{nodes}");
                }
                // The pointer on a cell finds its seat, and nothing far from all of them.
                for seat in [0, nodes / 2, nodes - 1] {
                    let (at, cell) = front
                        .cells
                        .iter()
                        .enumerate()
                        .filter_map(|(at, cell)| Some((at, (*cell)?)))
                        .nth(seat)
                        .expect("a cell");
                    let found = front.seat_at(cell.0 + wide / 2.0, cell.1 + tall / 2.0);
                    assert_eq!(found, Some(at as Seat));
                }
                assert_eq!(front.seat_at(width + 80.0, height + 80.0), None);
            }
        }
    }

    #[test]
    fn the_zones_are_spread_over_the_column() {
        let front = Front::of(&fleet::snapshot(40), WindowClass::Usual, 430.0, 130.0);
        let (first, last) = (front.zones[0], front.zones[2]);
        assert_eq!((first.0, last.0 + last.1), (0.0, 430.0));
        assert_eq!(front.cell, (57.0, 12.0));
    }

    #[test]
    fn a_cell_has_words_when_there_is_room_for_them() {
        let words = |nodes, size, width, height| {
            Front::of(&fleet::snapshot(nodes), size, width, height).words()
        };
        let usual = |nodes| words(nodes, WindowClass::Usual, 430.0, 130.0);
        assert_eq!(
            [1, 40, 500].map(usual),
            [Words::Two, Words::Line, Words::None]
        );
        let small = |width| words(40, WindowClass::Small, width, 116.0);
        assert_eq!([366.0, 303.0].map(small), [Words::Line, Words::None]);
    }

    #[test]
    fn what_every_name_starts_with_is_cut_at_a_hyphen() {
        let start = |names: &[&str]| shared_start(names.iter().copied());
        assert_eq!(start(&["eu-west-1a", "eu-west-1b"]), "eu-west-".len());
        assert_eq!(start(&["worker-001"]), 0, "one name stays whole");
        assert_eq!(start(&["alpha", "beta"]), 0);
        assert_eq!(start(&[]), 0);
    }
}
