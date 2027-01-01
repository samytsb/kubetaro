//! The Overview (`Screen::Overview`): the headline ([`hero`]) over the picture of the header
//! ([`super::header`]), and on the slab the lead chart with its lanes ([`lead`]), the problems
//! ([`problems`]), then the cabinets ([`cabinets`]), the namespaces ([`namespaces`]), what is
//! free ([`capacity`]) and a last line for the volumes and the Services (O1 to O6 of
//! `docs/behaviour.md`).
//!
//! Every part starts from one [`page::Page`], so that two figures of one thing never
//! disagree. The geometry and the keyboard are in [`crate::overview`]; this module gives
//! the keyboard what the page holds ([`board`]).
//!
//! Each part has its place ([`crate::overview::deck`]) and keeps it: what is not there leaves
//! it empty, or to the sentence that says why. The slab scrolls only when such a sentence, or
//! the check of a refusal, needs more than its place.

mod cabinets;
mod capacity;
mod hero;
mod lead;
mod namespaces;
pub(super) mod page;
mod problems;
mod table;

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::overview::{OverviewBucket, OverviewSeries, OverviewWarning, Reading};
use kd_api::{Kind, ObjectKey, Params, UnixMillis};
use kd_catalog::keys as ui_keys;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::overview::keys;
use kd_catalog::room::keys as room_keys;

use super::View;
use super::banner::{copied_text, copy_command};
use crate::overview::deck::Rect;
use crate::overview::marks::Mark;
use crate::overview::{Board, Entry, History, Shelf, Stop, Target, history, kinds, reading_age};
use crate::state::Region;

use page::{Note, Page, Place, counted, opens};

/// "Nodes", as the sidebar has it.
const NODES: &str = "kinds.label..nodes";
/// One minute, in milliseconds.
const MINUTE: i64 = 60_000;
/// One day.
const DAY: i64 = 24 * 60 * MINUTE;

/// The page: it fills the panel, over the picture of the header. It is the content region of
/// the keyboard (Cmd+2).
pub fn overview_screen(view: &View) -> Element {
    let page = Page::of(view);
    let mut element = view.handles.table;
    let mut scroller = view.handles.deck;
    let mut state = view.state;
    let focused = view.ui.focus == Region::Table && !view.ui.picker.open;
    let notes = page.notes();
    let (height, content) = (page.deck.height, page.content(&notes));
    let class = if content > height {
        "deck on-slab tall"
    } else {
        "deck on-slab"
    };
    let said = said(&page);
    rsx! {
        main {
            class: "over-page",
            tabindex: "-1",
            onmounted: move |event| {
                let mounted = event.data();
                element.set(Some(mounted.clone()));
                if focused {
                    spawn(async move {
                        let _ = mounted.set_focus(true).await;
                    });
                }
            },
            onfocus: move |_| {
                if state.peek().focus != Region::Table {
                    state.write().focus = Region::Table;
                }
            },
            {hero::render(&page)}
            div {
                class,
                height: "{height}px",
                onmounted: move |event| scroller.set(Some(event.data())),
                div { class: "deck-in", height: "{content}px",
                    {lead::render(&page)}
                    {problems::render(&page)}
                    {second_row(&page, &notes)}
                    {last_line(&page)}
                    {noted(&page, &notes, Place::Foot)}
                    {table::render(&page)}
                }
            }
            p { class: "said", role: "status", "aria-live": "polite", "{said}" }
        }
    }
}

/// The cabinets, the namespaces and the free room, each on its column.
fn second_row(page: &Page<'_>, notes: &[Note]) -> Element {
    // Nothing of the cluster is known yet.
    if page.fleet.is_none() {
        return rsx! {};
    }
    let named = page.has_namespaces();
    let cabinets = page.has_cabinets();
    rsx! {
        if cabinets {
            {cabinets::render(page)}
        } else {
            {noted(page, notes, Place::Cabinets)}
        }
        if named {
            {namespaces::render(page)}
        }
        if let Some(free) = page.free() {
            {capacity::render(page, &free)}
        } else {
            {noted(page, notes, Place::Free)}
        }
    }
}

/// The place of the column `index` in the second row.
fn cell(page: &Page<'_>, index: usize) -> Rect {
    let (x, w) = page.deck.columns[index];
    Rect {
        x,
        y: page.deck.row.y,
        w,
        h: page.deck.row.h,
    }
}

/// Keeps the element of a stop, to bring it into view when the slab scrolls.
fn keep(page: &Page<'_>, stop: Stop) -> impl FnMut(MountedEvent) + 'static {
    let mut stops = page.view.handles.deck_stops;
    move |event| {
        stops.write().insert(stop, event.data());
    }
}

/// The sentences of `place`: what the page cannot show of the Nodes, each with its check when
/// a right is missing (O3).
fn noted(page: &Page<'_>, notes: &[Note], place: Place) -> Element {
    let here: Vec<(usize, &Note)> = notes
        .iter()
        .enumerate()
        .filter(|(_, note)| note.place == place)
        .collect();
    if here.is_empty() {
        return rsx! {};
    }
    let lines = here.into_iter().map(|(index, note)| {
        let check = note
            .command
            .as_ref()
            .map(|command| check(page, &format!("note-check-{index}"), command));
        rsx! {
            div { key: "{index}", class: "deck-note",
                p { "{note.text}" }
                {check}
            }
        }
    });
    if place == Place::Foot {
        let (left, width) = page.deck.columns[2];
        return rsx! {
            div { class: "deck-last foot-note", role: "status", left: "{left}px", max_width: "{width}px", {lines} }
        };
    }
    // The title says what is missing; the sentence is in the place of its chart.
    let (column, title) = match place {
        Place::Cabinets => (0, NODES),
        _ => (2, room_keys::FREE),
    };
    let title = page.catalog().text(title);
    let Rect { x, y, w, .. } = cell(page, column);
    rsx! {
        section { class: "deck-notes", role: "status", left: "{x}px", top: "{y}px", width: "{w}px",
            h3 { class: "f-secondary",
                span { "{title}" }
            }
            {lines}
        }
    }
}

/// `kubectl auth can-i …` and "Copier la commande".
fn check(page: &Page<'_>, id: &str, command: &str) -> Element {
    let view = page.view.clone();
    let label = copied_text(&view, id, command)
        .unwrap_or_else(|| page.catalog().text(ui_keys::ACTION_COPY_COMMAND));
    let copied = id.to_string();
    let text = command.to_string();
    rsx! {
        div { class: "deck-check",
            code { class: "f-mono-inline", id: "{id}", title: "{command}", "{command}" }
            button {
                r#type: "button",
                onclick: move |_| copy_command(&view, &copied, &text),
                "{label}"
            }
        }
    }
}

/// The volume claims under the cabinets and the Services under the namespaces, each a link to
/// its list. A refusal has a second line, with its check.
fn last_line(page: &Page<'_>) -> Element {
    let Some(line) = page.last_line() else {
        return rsx! {};
    };
    let class = page.stop_class("deck-foot", Stop::LastLine);
    let claims = split(page, "persistentvolumeclaims", line.claims(), claims(page));
    let services = split(page, "services", line.services(), services(page));
    let parts = [claims, services].into_iter().zip(page.deck.columns);
    let parts = parts.enumerate().filter_map(|(index, (part, (left, width)))| {
        let part = part?;
        Some(rsx! {
            div { key: "{index}", class: "deck-last", left: "{left}px", max_width: "{width}px", {part} }
        })
    });
    rsx! {
        section { id: Stop::LastLine.id(), class: "{class}", role: "group", tabindex: "-1", onmounted: keep(page, Stop::LastLine), {parts} }
    }
}

/// What stands on the last line for a reading: its figure, or why there is none, with the
/// check of a refusal.
fn split<T>(
    page: &Page<'_>,
    resource: &str,
    reading: &Reading<T>,
    figure: Option<Element>,
) -> Option<Element> {
    if figure.is_some() {
        return figure;
    }
    let (text, whole) = reading_state(page.view, reading, resource)?;
    let check = matches!(reading, Reading::Forbidden { .. })
        .then(|| page.check(resource))
        .flatten()
        .map(|command| check(page, &format!("last-check-{resource}"), &command));
    Some(rsx! {
        p { class: "cut", role: "status", title: "{whole}", "{text}" }
        {check}
    })
}

/// "36 demandes de volume liées, □ 2 en attente".
fn claims(page: &Page<'_>) -> Option<Element> {
    let catalog = page.catalog();
    let reading = page.last_line()?.claims();
    let claims = reading.value()?;
    let bound = reading_count(page.view, reading, claims.bound);
    let text = catalog.text_count(room_keys::VOLUMES_BOUND, u64::from(claims.bound), &[]);
    let text = text.replacen(&catalog.count(u64::from(claims.bound)), &bound, 1);
    let waiting = (claims.pending > 0).then(|| {
        let count = u64::from(claims.pending);
        let text = catalog.text_count(room_keys::VOLUMES_PENDING, count, &[]);
        (text, catalog.count(count))
    });
    let target = Target::Kind {
        kind: kinds::persistent_volume_claims(),
        namespace: None,
    };
    let second = waiting.as_ref().map(|(text, _)| text.as_str());
    let words = Said::of(page, reading, &text, second);
    Some(link(
        page,
        target,
        0,
        words,
        rsx! {
            {counted(&text, &bound)}
            if let Some((text, count)) = waiting {
                ", "
                i { class: "k k-pending hollow" }
                {counted(&text, &count)}
            }
        },
    ))
}

/// "231 Services, ■ 7 sans endpoints".
fn services(page: &Page<'_>) -> Option<Element> {
    let catalog = page.catalog();
    let line = page.last_line()?;
    let reading = line.services();
    let total = reading.value()?.total();
    let shown = reading_count(page.view, reading, total);
    let text = catalog.text_count(room_keys::SERVICES, u64::from(total), &[]);
    let text = text.replacen(&catalog.count(u64::from(total)), &shown, 1);
    let without = line
        .endpoints()
        .value()
        .map(|endpoints| endpoints.total.saturating_sub(endpoints.ready))
        .filter(|without| *without > 0)
        .map(|without| {
            let count = u64::from(without);
            let text = catalog.text_count(room_keys::SERVICES_WITHOUT, count, &[]);
            (text, catalog.count(count))
        });
    let target = Target::Kind {
        kind: kinds::services(),
        namespace: None,
    };
    let index = usize::from(line.claims().value().is_some());
    let second = without.as_ref().map(|(text, _)| text.as_str());
    let words = Said::of(page, reading, &text, second);
    Some(link(
        page,
        target,
        index,
        words,
        rsx! {
            {counted(&text, &shown)}
            if let Some((text, count)) = without {
                ", "
                i { class: "k k-crash" }
                {counted(&text, &count)}
            }
        },
    ))
}

/// What a figure of the last line says besides its drawing.
struct Said {
    /// The age of an old reading.
    note: Option<String>,
    /// All of it: a narrow column cuts the line.
    whole: String,
}

impl Said {
    fn of<T>(page: &Page<'_>, reading: &Reading<T>, first: &str, second: Option<&str>) -> Said {
        let note = reading_note(page.view, reading);
        let mut whole = first.to_string();
        for (between, part) in [(", ", second), (" · ", note.as_deref())] {
            if let Some(part) = part {
                whole.push_str(between);
                whole.push_str(part);
            }
        }
        Said { note, whole }
    }
}

/// A figure of the last line: a link to its list, with the age of an old reading.
fn link(page: &Page<'_>, target: Target, index: usize, words: Said, content: Element) -> Element {
    let on = page.marked(Stop::LastLine) == Some(index);
    let Said { note, whole } = words;
    rsx! {
        button { class: if on { "last-link on" } else { "last-link" }, r#type: "button", title: "{whole}", onclick: opens(page.view, target),
            {content}
            if let Some(note) = note {
                span { class: "aged", " · {note}" }
            }
        }
    }
}

// ---------------------------------------------------------------- for the keyboard

/// What the page of `view` holds now, for the keys ([`crate::overview::overview_key`]).
pub(super) fn board(view: &View) -> Board {
    let page = Page::of(view);
    let from = |stop: Stop, entries: Vec<Entry>, start: usize| Shelf {
        stop,
        entries,
        start,
    };
    let mut stops = vec![from(Stop::Headline, hero::entries(&page), 0)];
    stops.extend(lead::shelf(&page));
    stops.push(from(Stop::Problems, problems::entries(&page), 0));
    if page.has_cabinets() {
        let (entries, start) = cabinets::entries(&page);
        stops.push(from(Stop::Cabinets, entries, start));
    }
    if page.has_namespaces() {
        stops.push(from(Stop::Namespaces, namespaces::entries(&page), 0));
    }
    if let Some(free) = page.free() {
        stops.push(from(Stop::FreeRoom, capacity::entries(&page, &free), 0));
    }
    if let Some(line) = page.last_line() {
        stops.push(from(Stop::LastLine, last_entries(&page, &line), 0));
    }
    Board {
        stops,
        issue: page.issues.first().map(Target::issue),
    }
}

fn last_entries(page: &Page<'_>, line: &page::LastLine<'_>) -> Vec<Entry> {
    let catalog = page.catalog();
    let entry = |kind, say| Entry {
        mark: Mark::default(),
        target: Some(Target::Kind {
            kind,
            namespace: None,
        }),
        say,
    };
    let claims = line.claims().value().map(|claims| {
        let bound = u64::from(claims.bound);
        entry(
            kinds::persistent_volume_claims(),
            catalog.text_count(room_keys::VOLUMES_BOUND, bound, &[]),
        )
    });
    let services = line.services().value().map(|services| {
        let total = u64::from(services.total());
        entry(
            kinds::services(),
            catalog.text_count(room_keys::SERVICES, total, &[]),
        )
    });
    claims.into_iter().chain(services).collect()
}

/// The sentence of what is marked, for a screen reader: the mark of the keyboard, else the
/// name of the stop it is on.
fn said(page: &Page<'_>) -> String {
    let ui = &page.view.ui;
    let Some(stop) = ui.overview.cursor.filter(|stop| page.at_stop(*stop)) else {
        return String::new();
    };
    let Some(mark) = ui.overview.mark else {
        let name = match stop {
            // A line and a sentence say themselves.
            Stop::Headline | Stop::LastLine => return String::new(),
            Stop::Lead => room_keys::LEAD,
            Stop::Problems => kd_catalog::issues::keys::TITLE,
            Stop::Cabinets => room_keys::CABINETS,
            Stop::Namespaces => room_keys::BY_NAMESPACE,
            Stop::FreeRoom => room_keys::FREE,
        };
        return page.catalog().text(name);
    };
    let board = board(page.view);
    let entry = board.shelf(stop).and_then(|shelf| shelf.entries.get(mark));
    entry.map(|entry| entry.say.clone()).unwrap_or_default()
}

// ---------------------------------------------------------------- shared words

/// The amber triangle of a warning.
pub(super) fn warning_icon(size: u32) -> Element {
    rsx! {
        svg {
            class: "sev watch",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 16 16",
            "aria-hidden": "true",
            path { class: "bg", d: "M7.1 1.9a1 1 0 0 1 1.8 0l6.2 11.2a1 1 0 0 1-.9 1.5H1.8a1 1 0 0 1-.9-1.5Z" }
            path { class: "fg", d: "M8 6v3.2" }
            circle { class: "dot", cx: "8", cy: "11.6", r: ".95" }
        }
    }
}

/// A count of a reading: "1 846", or "1 846+" when the list was cut.
fn reading_count<T>(view: &View, reading: &Reading<T>, value: u32) -> String {
    let catalog = view.catalog();
    let text = catalog.count(u64::from(value));
    match reading {
        Reading::Ready {
            truncated: true, ..
        } => catalog.text_with(keys::LOWER_BOUND, &[("count", &text)]),
        _ => text,
    }
}

/// Why a reading of `resource`, a kind of the core group, has no value: not read yet, refused by
/// RBAC ("Vue limitée : list refusé sur services"), or failed ("Lecture impossible (Services),
/// nouvel essai…"). With its tooltip: the same, or why it failed, which no column can hold.
fn reading_state<T>(view: &View, reading: &Reading<T>, resource: &str) -> Option<(String, String)> {
    let catalog = view.catalog();
    let text = match reading {
        Reading::Ready { .. } => return None,
        Reading::Pending => catalog.text(keys::READING_PENDING),
        Reading::Forbidden { .. } => catalog.text_with(
            kind_keys::FORBIDDEN,
            &[("verb", "list"), ("resource", resource)],
        ),
        Reading::Failed { code, .. } => {
            let failed = |of: &str| catalog.text_with(kind_keys::FAILED, &[("code", of)]);
            let params = Params::from([(param::KIND.to_string(), resource.to_string())]);
            let why = catalog.label(*code, &params, view.frame.now);
            let kind = catalog.text(&kd_catalog::kinds::label_key("", resource));
            return Some((failed(&kind), failed(&why)));
        }
    };
    Some((text.clone(), text))
}

/// "relevé à 18:31" next to the title of a card whose reading is old.
fn reading_note<T>(view: &View, reading: &Reading<T>) -> Option<String> {
    let catalog = view.catalog();
    reading_age(reading, view.frame.now).map(|at| {
        catalog.text_with(
            keys::READ_AT,
            &[("time", &catalog.date_time(at, view.frame.now))],
        )
    })
}

/// The label of a bucket in a tooltip: "Aujourd'hui, 18:00", "Hier, 18:00",
/// "12/11, 18:00".
pub(super) fn when(view: &View, at: UnixMillis) -> String {
    let catalog = view.catalog();
    let now = view.frame.now;
    let time = catalog.time(at);
    if catalog.date_time(at, now) == time {
        catalog.text_with(keys::TODAY_AT, &[("time", &time)])
    } else if catalog.date(at, now) == catalog.date(now - DAY, now) {
        catalog.text_with(keys::YESTERDAY_AT, &[("time", &time)])
    } else {
        catalog.text_with(
            keys::DAY_AT,
            &[("date", &catalog.date(at, now)), ("time", &time)],
        )
    }
}

/// The note over a chart while the history is not as long as the range.
fn history_note(view: &View, series: Option<&OverviewSeries>) -> Option<String> {
    let catalog = view.catalog();
    match history(series?) {
        History::Full => None,
        History::Starting => Some(catalog.text(keys::HISTORY_STARTING)),
        History::Filling { minutes } => {
            let duration = minutes_text(view, minutes);
            Some(catalog.text_count(
                keys::HISTORY_FILLING,
                u64::try_from(minutes).unwrap_or(0),
                &[("duration", &duration)],
            ))
        }
    }
}

/// A duration in minutes: "moins d'une minute", "47 min", "2 h", "3 h 15 min".
pub(super) fn minutes_text(view: &View, minutes: i64) -> String {
    let catalog = view.catalog();
    if minutes < 1 {
        catalog.text(keys::DURATION_UNDER_MINUTE)
    } else if minutes < 60 {
        catalog.text_with(keys::DURATION_MINUTES, &[("count", &minutes.to_string())])
    } else if minutes % 60 == 0 {
        catalog.text_with(
            keys::DURATION_HOURS,
            &[("hours", &(minutes / 60).to_string())],
        )
    } else {
        catalog.text_with(
            keys::DURATION_HOURS_MINUTES,
            &[
                ("hours", &(minutes / 60).to_string()),
                ("minutes", &(minutes % 60).to_string()),
            ],
        )
    }
}

/// "18:00 – 19:00" (the day too when it is not today).
fn period_title(view: &View, bucket: &OverviewBucket, bucket_ms: i64) -> String {
    let catalog = view.catalog();
    let now = view.frame.now;
    let start = if catalog.date_time(bucket.start, now) == catalog.time(bucket.start) {
        catalog.time(bucket.start)
    } else {
        when(view, bucket.start)
    };
    let end = catalog.time(bucket.start + bucket_ms);
    catalog.text_with(keys::PERIOD, &[("start", &start), ("end", &end)])
}

/// The object of a warning, when the app can open it: a Pod, an ExternalSecret, or
/// a kind of the generic browser.
pub(super) fn warning_object(view: &View, warning: &OverviewWarning) -> Option<ObjectKey> {
    let kind = match warning.kind.as_str() {
        "Pod" => Kind::Pod,
        "ExternalSecret" => Kind::ExternalSecret,
        other => {
            view.frame
                .kinds
                .kinds
                .iter()
                .find(|kind| kind.name == other && kind.can_list)?
                .kind
        }
    };
    Some(match &warning.namespace {
        Some(namespace) => ObjectKey::namespaced(kind, namespace, &warning.name),
        None => ObjectKey::cluster(kind, &warning.name),
    })
}
