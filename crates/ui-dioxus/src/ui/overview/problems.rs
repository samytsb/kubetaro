//! "5 problèmes": the open issues beside the lead chart, the same five with the same numbers
//! as on its time axis (O1, O4 of `docs/behaviour.md`). A row says what is wrong, on which
//! object and since when; it opens the issue, and pointing at it marks its number on the chart.
//!
//! When nothing is open, the list says what ended in the period of the chart. That comes from
//! the history on disk, by the rule the chart itself uses ([`crate::overview::lead::ended`]):
//! the issues solved since the app started would not go back a day.

use dioxus::prelude::*;
use kd_api::OverviewRange;
use kd_api::issues::Issue;
use kd_catalog::issues::keys as issue_keys;
use kd_catalog::overview::keys as ov;
use kd_catalog::room::keys;

use super::page::{NUMBERED, Page, clock, counted, enter, lasted, leave, of_issue, opens, pins};
use super::{MINUTE, keep, minutes_text};
use crate::overview::deck::{Deck, Rect};
use crate::overview::lead::{Ended, ended};
use crate::overview::marks::Mark;
use crate::overview::{Entry, Stop, Target};
use crate::state::Screen;
use crate::text::{Face, display_safe, face_width, middle_fit};

/// The highest a row of an open issue gets, and one of what ended.
const ROW: (f32, f32) = (76.0, 62.0);
/// The button under the open issues.
const ALL: (f32, f32) = (26.0, 28.0);

/// What the part says.
enum List<'a> {
    /// The issues are not read yet.
    Waiting,
    /// No Pod may be read: nothing says what is wrong, and no count is written.
    Unread,
    /// Pods fail, and no issue names them yet.
    Unnamed,
    /// The first open issues with their numbers, how many are open, and whether those left
    /// out have a button.
    Open {
        rows: Vec<(usize, &'a Issue)>,
        count: u64,
        still: bool,
    },
    /// Nothing is open: what ended in the period, the newest first, and whether every source
    /// was read: without one, "0" would be said of what nobody knows.
    Calm { runs: Vec<Ended>, whole: bool },
}

impl<'a> List<'a> {
    fn of(page: &Page<'a>) -> List<'a> {
        if let Some(at) = page.moment.filter(|_| !page.issues.is_empty()) {
            // Those that had begun, with the numbers they have now. The start of an issue the
            // host left out is not known.
            let begun =
                |(_, issue): &(usize, &Issue)| issue.since.is_some_and(|since| since <= at.end);
            let all: Vec<_> = page.issues.iter().enumerate().filter(begun).collect();
            let count = all.len() as u64;
            return List::Open {
                rows: all.into_iter().take(NUMBERED).collect(),
                count,
                still: true,
            };
        }
        if !page.issues.is_empty() {
            return List::Open {
                rows: page.numbered().collect(),
                count: page.open_count(),
                still: false,
            };
        }
        if page.unread {
            return List::Unread;
        }
        match page.now {
            _ if page.view.data.issues.is_none() => List::Waiting,
            None => List::Waiting,
            Some(now) if now.failing() > 0 => List::Unnamed,
            Some(_) if !page.answered() => List::Waiting,
            // At a moment too: the row that is pointed at stays under the pointer.
            Some(_) => {
                let mut runs = ended(&page.points);
                runs.reverse();
                runs.truncate(NUMBERED);
                List::Calm {
                    runs,
                    whole: page.unread_sources().is_empty(),
                }
            }
        }
    }
}

/// The part, in the third column beside the lead chart.
pub(super) fn render(page: &Page<'_>) -> Element {
    let catalog = page.catalog();
    let Rect { x, y, w, h } = page.deck.problems;
    let class = page.stop_class("pbs", Stop::Problems);
    let name = catalog.text(issue_keys::TITLE);
    let sentence = |text: String| {
        rsx! {
            p { class: "quiet", role: "status", "{text}" }
        }
    };
    let (title, body) = match List::of(page) {
        List::Waiting => {
            let text = catalog.text(ov::READING_PENDING);
            let wait = rsx! {
                p { class: "quiet deck-wait", "{text}" }
            };
            (None, wait)
        }
        // The headline says it, with its check.
        List::Unread => (None, sentence(catalog.text(keys::UNREAD_PODS))),
        List::Unnamed => (None, sentence(catalog.text(keys::UNNAMED_FAILURES))),
        List::Open { rows, count, still } => {
            let key = if still {
                keys::STILL_OPEN
            } else {
                keys::PROBLEMS
            };
            (Some((key, count)), open(page, &rows, count, still))
        }
        List::Calm { runs, whole } => (whole.then_some((keys::PROBLEMS, 0)), calm(page, &runs)),
    };
    let title = match title {
        Some((key, count)) => {
            let text = catalog.text_count(key, count, &[]);
            counted(&text, &catalog.count(count))
        }
        None => rsx! { "{name}" },
    };
    rsx! {
        section { id: Stop::Problems.id(), class: "{class}", role: "group", tabindex: "-1", "aria-label": "{name}",
            left: "{x}px", top: "{y}px", width: "{w}px", height: "{h}px",
            onmounted: keep(page, Stop::Problems),
            h3 {
                span { {title} }
            }
            {body}
        }
    }
}

/// The height left to `rows` rows under the title when `other` pixels are taken, at most
/// `most` for each.
fn row_height(deck: &Deck, rows: usize, other: f32, most: f32) -> f32 {
    let title = deck.size.pick(24.0, 32.0);
    let share = (deck.problems.h - title - other) / rows.max(1) as f32;
    (share.min(most) * 10.0).floor() / 10.0
}

/// The open issues, and the button for those that have no row.
fn open(page: &Page<'_>, rows: &[(usize, &Issue)], count: u64, still: bool) -> Element {
    // At a moment the list of now has another count.
    let more = !still && count > rows.len() as u64;
    let button = page.deck.size.pick(ALL.0, ALL.1);
    // One issue does not fill the column, and five have their place whatever their number.
    let other = if more { button } else { 0.0 };
    let height = row_height(&page.deck, rows.len(), other, ROW.0);
    let at = page.marked(Stop::Problems);
    let (big, small) = page.deck.size.pick((13.0, 12.0), (14.0, 12.5));
    // Less the column of the number, and what the letters are wider here than in the tables
    // of the widths.
    let room = f64::from(page.deck.problems.w - 30.0) * 0.97;
    let lines = rows.iter().enumerate().map(|(place, (index, issue))| {
        let row = Row::of(page, *index, issue);
        let mark = of_issue(issue);
        let mut class = String::from("pb");
        if page.mark.issue == mark.issue {
            class.push_str(" lit");
        }
        if at == Some(place) {
            class.push_str(" on");
        }
        let say = row.say();
        let Row {
            rank,
            object,
            since,
            lasted,
            ..
        } = row;
        let title = crate::issues::cut_title(page.catalog(), issue, page.view.frame.now, room, big);
        let beside = since.as_ref().map_or(0.0, |since| {
            let since = face_width(since, small, Face::Cell);
            since + face_width(&lasted, small, Face::Strong) + 20.0
        });
        let object = cut_object(&object, room - beside, small);
        rsx! {
            li { key: "{index}", height: "{height}px",
                button {
                    class: "{class}",
                    r#type: "button",
                    title: "{say}",
                    "aria-label": "{say}",
                    onmouseenter: enter(page.view, mark),
                    onmouseleave: leave(page.view),
                    onclick: opens(page.view, Target::issue(issue)),
                    span { class: if *index == 0 { "pb-n first" } else { "pb-n" }, "{rank}" }
                    span { class: "pb-t", "{title}" }
                    span { class: "pb-o", "{object}" }
                    if let Some(since) = since {
                        span { class: "pb-s", "{since}"
                            b { "{lasted}" }
                        }
                    }
                }
            }
        }
    });
    let all = more.then(|| {
        let text = see_all(page, count);
        let class = if at == Some(rows.len()) {
            "pb-all f-body on"
        } else {
            "pb-all f-body"
        };
        rsx! {
            button { class, r#type: "button", height: "{button}px", onclick: opens(page.view, Target::Screen(Screen::Issues)), "{text}" }
        }
    });
    rsx! {
        if !rows.is_empty() {
            ol { {lines} }
        }
        {all}
    }
}

/// `object`, `ns/name`, within `room`: the name gives way in its middle first, then the
/// namespace, and the `/` stays. Half of the room is for the name: it tells two objects apart.
fn cut_object(object: &str, room: f64, size: f64) -> String {
    let fit = |text: &str, room: f64| middle_fit(text, room, size, Face::Cell).into_owned();
    let Some((namespace, name)) = object.split_once('/') else {
        return fit(object, room);
    };
    // The pixel that a width has more is counted once for the two parts.
    let width = |text: &str| face_width(text, size, Face::Cell) - 1.0;
    let name = fit(name, (room - width(namespace) - width("/")).max(room / 2.0));
    let namespace = fit(namespace, room - width("/") - width(&name));
    format!("{namespace}/{name}")
}

/// "Voir les 40 problèmes": more than have a row, so never one.
fn see_all(page: &Page<'_>, count: u64) -> String {
    let catalog = page.catalog();
    let count = catalog.count(count);
    catalog.text_with(keys::SEE_PROBLEMS, &[("count", &count)])
}

/// A row of an open issue, in words.
struct Row {
    rank: String,
    title: String,
    /// `ns/name` of what causes it.
    object: String,
    /// "depuis 06:29"; `None` when nobody knows.
    since: Option<String>,
    /// "2 h 43 min".
    lasted: String,
}

impl Row {
    fn of(page: &Page<'_>, index: usize, issue: &Issue) -> Row {
        let catalog = page.catalog();
        let title = crate::issues::title(catalog, issue, page.view.frame.now);
        Row {
            rank: catalog.count(index as u64 + 1),
            title: display_safe(&title).into_owned(),
            object: crate::issues::qualified(&issue.cause.key),
            since: issue.since.map(|since| {
                let key = if issue.since_observed {
                    issue_keys::SEEN_SINCE
                } else {
                    keys::SINCE_BUCKET
                };
                catalog.text_with(key, &[("time", &clock(page, since))])
            }),
            lasted: lasted(page, issue),
        }
    }

    /// The whole row, for the tooltip and a screen reader.
    fn say(&self) -> String {
        let mut text = format!("{}. {}, {}", self.rank, self.title, self.object);
        if let Some(since) = &self.since {
            text.push_str(&format!(", {since}, {}", self.lasted));
        }
        text
    }
}

/// What ended in the period of the chart.
fn calm(page: &Page<'_>, runs: &[Ended]) -> Element {
    let catalog = page.catalog();
    // The history has not answered: the title is true already.
    if page.series.is_none() {
        let text = catalog.text(ov::READING_PENDING);
        return rsx! {
            p { class: "quiet deck-wait", "{text}" }
        };
    }
    let period = catalog.text(if runs.is_empty() {
        keys::NONE_ENDED
    } else {
        match page.view.ui.overview.range {
            OverviewRange::Hour => keys::ENDED_HOUR,
            OverviewRange::Day => keys::ENDED_DAY,
            OverviewRange::Week => keys::ENDED_WEEK,
        }
    });
    // The sentence takes a line and the space around it.
    let height = row_height(&page.deck, runs.len(), 39.0, ROW.1);
    let at = page.marked(Stop::Problems);
    let shown = page.moment.map(|moment| moment.start);
    let rows = runs.iter().enumerate().map(|(index, run)| {
        let mark = of_run(run);
        let words = run_words(page, run);
        let hours = run_hours(page, run);
        let lasted = minutes_text(page.view, (run.to - run.from) / MINUTE);
        let mut class = String::from("pb");
        if shown.is_some_and(|start| run.from <= start && start < run.to) {
            class.push_str(" lit");
        }
        if at == Some(index) {
            class.push_str(" on");
        }
        let square = if run.failing {
            "k k-crash"
        } else {
            "k k-pending hollow"
        };
        let say = format!("{words}, {hours}, {lasted}");
        rsx! {
            li { key: "{run.from}", height: "{height}px",
                button {
                    class: "{class}",
                    r#type: "button",
                    title: "{say}",
                    "aria-label": "{say}",
                    onmouseenter: enter(page.view, mark.clone()),
                    onmouseleave: leave(page.view),
                    onclick: pins(page.view, mark),
                    i { class: square }
                    span { class: "pb-t", "{words}" }
                    span { class: "pb-o", "{hours}" }
                    span { class: "pb-s",
                        b { "{lasted}" }
                    }
                }
            }
        }
    });
    rsx! {
        p { class: "quiet", "{period}" }
        if !runs.is_empty() {
            ol { class: "ended", {rows} }
        }
    }
}

/// The mark of the first period of a run.
fn of_run(run: &Ended) -> Mark {
    Mark {
        moment: Some(run.from),
        ..Mark::default()
    }
}

/// "1 Pod en échec", "1 Pending": as on the chart.
fn run_words(page: &Page<'_>, run: &Ended) -> String {
    let catalog = page.catalog();
    let count = u64::from(run.pods);
    if run.failing {
        catalog.text_count(keys::FAILING_PODS, count, &[])
    } else {
        catalog.text_with(keys::PENDING_COUNT, &[("count", &catalog.count(count))])
    }
}

/// "21:00 – 23:00"; over a week, with the day.
fn run_hours(page: &Page<'_>, run: &Ended) -> String {
    let catalog = page.catalog();
    let start = match page.view.ui.overview.range {
        OverviewRange::Week => clock(page, run.from),
        _ => catalog.time(run.from),
    };
    let end = catalog.time(run.to);
    catalog.text_with(ov::PERIOD, &[("start", &start), ("end", &end)])
}

/// What the mark of the keyboard goes through: the rows, then the button for all of them.
pub(super) fn entries(page: &Page<'_>) -> Vec<Entry> {
    match List::of(page) {
        List::Waiting | List::Unread | List::Unnamed => Vec::new(),
        List::Open { rows, count, still } => {
            let more = !still && count > rows.len() as u64;
            let all = more.then(|| Entry {
                mark: Mark::default(),
                target: Some(Target::Screen(Screen::Issues)),
                say: see_all(page, count),
            });
            rows.into_iter()
                .map(|(index, issue)| Entry {
                    mark: of_issue(issue),
                    target: Some(Target::issue(issue)),
                    say: Row::of(page, index, issue).say(),
                })
                .chain(all)
                .collect()
        }
        List::Calm { runs, .. } => runs
            .iter()
            .map(|run| Entry {
                mark: of_run(run),
                target: None,
                say: format!("{}, {}", run_words(page, run), run_hours(page, run)),
            })
            .collect(),
    }
}
