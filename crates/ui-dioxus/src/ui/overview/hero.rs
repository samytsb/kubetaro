//! The headline of the Overview, in the header: since when, what is wrong in one
//! sentence, why in another, and where to go (O1 of `docs/behaviour.md`).
//!
//! It asks nothing: the title is the one of the Issues screen, the cause is read in the
//! chain the issue already carries. The block is as wide as the picture of the header leaves
//! it, so a title is never over the picture: a long one takes the next size down, then two
//! lines ([`Fit`]). A banner makes the slot lower, and the style sheet then drops the cause,
//! then the time (the slot is a size container): the slab never moves.

use dioxus::prelude::*;
use kd_api::fleet::{NodeSource, PodCoverage};
use kd_api::issues::{Issue, IssueSource};
use kd_api::view::ListView;
use kd_catalog::room::keys;

use super::check;
use super::page::{Page, Story, clock, lasted, opens, pods_text, say_period};
use crate::overview::deck::WindowClass;
use crate::overview::marks::Mark;
use crate::overview::{Entry, Past, Stop, Target, kinds};
use crate::state::Screen;
use crate::text::{Face, Weight, display_safe, face_width, ui_text_width};

/// A button under the headline.
struct Button {
    label: String,
    target: Target,
    look: &'static str,
    keycap: Option<&'static str>,
}

/// The block, for `page`.
pub(super) fn render(page: &Page<'_>) -> Element {
    let catalog = page.catalog();
    let now = page.view.frame.now;
    // The cache, or a watch that fell silent: its time is beside the words it is about. An
    // account that reads some namespaces has a refusal there, which has no time and is said
    // where it matters (O3).
    let kept = page
        .summary
        .map(|summary| &summary.pods.freshness)
        .filter(|freshness| freshness.dated_at().is_some())
        .map(|freshness| catalog.freshness_badge(freshness, now));
    let mut since = None;
    let mut good = false;
    let mut cause: Option<String> = None;
    // Its tooltip, when the line leaves something out.
    let mut whole: Option<String> = None;
    let title = match page.story() {
        Story::Waiting => catalog.text(keys::WAITING),
        Story::Past(at) => {
            let time = clock(page, at.end);
            since = Some(catalog.text_with(keys::STATE_AT, &[("time", &time)]));
            match (at.past, page.counts()) {
                (Past::Counted, Some(pods)) => {
                    let mut words =
                        catalog.text_count(keys::RUNNING_PODS, u64::from(pods.running), &[]);
                    if pods.pending > 0 {
                        let waiting = u64::from(pods.pending);
                        words.push_str(&catalog.text_count(keys::AND_WAITING, waiting, &[]));
                    }
                    cause = Some(words);
                    if pods.failing() + pods.pending == 0 {
                        catalog.text(keys::NONE_WAITING)
                    } else {
                        catalog.text_count(keys::FAILING_PODS, u64::from(pods.failing()), &[])
                    }
                }
                _ => say_period(page, &at),
            }
        }
        Story::Issue(issue) => {
            since = started(page, issue);
            let title = crate::issues::title(catalog, issue, now);
            cause = cause_of(page, issue).filter(|cause| *cause != title);
            title
        }
        Story::Failing(count) => catalog.text_count(keys::FAILING_PODS, u64::from(count), &[]),
        // Never "all is well" of what nobody could read.
        Story::Unread { nodes, refused } => {
            cause = Some(catalog.text(if refused {
                keys::UNREAD_WHY
            } else {
                keys::UNREAD_FAILED
            }));
            catalog.text(if nodes {
                keys::UNREAD
            } else {
                keys::UNREAD_PODS
            })
        }
        // What was not read may hold a problem. What was read comes first, but for a count of
        // the Pods that misses some of their lists.
        Story::Partly => {
            let title = catalog.text(kd_catalog::issues::keys::NOTHING_OPEN_PARTLY);
            let unread = page.unread_sources();
            let size = page.deck.size;
            let pods = Some(IssueSource::Pods);
            let seen = (!unread.iter().any(|unread| unread.source == pods)).then(|| totals(page));
            let after = |missing: &str| match &seen {
                Some(seen) => format!("{seen} {missing}"),
                None => missing.to_string(),
            };
            whole = Some(after(&crate::issues::not_read(catalog, &unread)));
            // With a time over a title of two lines, a small window has one line left: the
            // count is then in the tooltip only.
            let one = size == WindowClass::Small && kept.is_some() && fit(&title, size) == Fit::Two;
            cause = Some(if one {
                crate::issues::not_read_short(catalog, &unread, |said| lines(said, size) == 1)
            } else {
                let fits = |said: &str| lines(&after(said), size) <= 2;
                after(&crate::issues::not_read_short(catalog, &unread, fits))
            });
            title
        }
        Story::Calm => {
            good = true;
            // What is kept from before was not checked now: its own time stands there.
            since = kept.is_none().then(|| {
                let time = catalog.time(now);
                catalog.text_with(keys::CALM_AT, &[("time", &time)])
            });
            cause = Some(totals(page));
            catalog.text(keys::CALM_TITLE)
        }
    };
    let title = display_safe(&title).into_owned();
    let cause = cause.map(|cause| display_safe(&cause).into_owned());
    let whole = whole.or_else(|| cause.clone()).unwrap_or_default();
    let fit = fit(&title, page.deck.size);
    let size = match fit {
        Fit::One => "hero-title f-headline",
        Fit::Smaller => "hero-title f-headline less",
        Fit::Two => "hero-title f-headline two",
    };
    let long = cause.as_deref().is_some_and(long);
    let mut class = page.stop_class("hero", Stop::Headline);
    let dated = since.is_some() || kept.is_some();
    for (word, on) in [
        ("calm", good),
        ("waiting", matches!(page.story(), Story::Waiting)),
        // Without a time over it the title keeps its place.
        ("low", !dated),
        ("tall", fit == Fit::Two),
        ("long", long),
        // Two sentences: what was read, then what was not.
        ("partly", matches!(page.story(), Story::Partly)),
    ] {
        if on {
            class.push(' ');
            class.push_str(word);
        }
    }
    // The buttons would open the lists of now: at a moment what is of now is said there.
    let now_only = page.moment.filter(|_| page.fleet.is_some()).map(|_| {
        let pinned = page.view.ui.marks.pin.moment.is_some();
        let pinned = pinned.then(|| format!(" {}", catalog.text(keys::PINNED)));
        format!(
            "{}{}",
            catalog.text(keys::ONLY_NOW),
            pinned.unwrap_or_default()
        )
    });
    let to_run = matches!(page.story(), Story::Unread { refused: true, .. })
        .then(|| page.check("pods"))
        .flatten();
    let marked = page.at_stop(Stop::Headline).then(|| {
        // Enter opens the first button before any move of the mark.
        page.marked(Stop::Headline).unwrap_or(0)
    });
    let buttons: Vec<Element> = buttons(page)
        .into_iter()
        .enumerate()
        .map(|(index, button)| {
            let class = if marked == Some(index) {
                format!("hero-btn f-control {} on", button.look)
            } else {
                format!("hero-btn f-control {}", button.look)
            };
            rsx! {
                button {
                    key: "{index}",
                    class: "{class}",
                    r#type: "button",
                    onclick: opens(page.view, button.target),
                    "{button.label}"
                    if let Some(keycap) = button.keycap {
                        span { class: "kbd", "{keycap}" }
                    }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "hero-slot",
            section { id: Stop::Headline.id(), class: "{class}", tabindex: "-1",
                if dated {
                    p { class: "hero-since f-control",
                        if !good && since.is_some() {
                            svg { width: "11", height: "12", view_box: "0 0 11 12", "aria-hidden": "true",
                                path { d: "M5.5 .4 10.3 3.2V8.8L5.5 11.6 .7 8.8V3.2Z" }
                            }
                        }
                        if let Some(since) = since {
                            span { "{since}" }
                        }
                        if let Some(kept) = kept {
                            span { class: "hero-kept", "{kept}" }
                        }
                    }
                }
                // Two lines are several texts, and WebKit drops the space where a line ends.
                h2 { class: size, title: "{title}", "aria-label": "{title}", {unbroken(&title)} }
                if let Some(cause) = cause {
                    p { class: "hero-cause f-sub", title: "{whole}", "{cause}" }
                }
                if !buttons.is_empty() {
                    div { class: "hero-acts", {buttons.into_iter()} }
                }
                if let Some(text) = now_only {
                    p { class: "hero-now f-body", role: "status", title: "{text}", "{text}" }
                }
                if let Some(command) = to_run {
                    {check(page, "hero-check", &command)}
                }
            }
        }
    }
}

/// The buttons as the keyboard goes through them.
pub(super) fn entries(page: &Page<'_>) -> Vec<Entry> {
    buttons(page)
        .into_iter()
        .map(|button| Entry {
            mark: Mark::default(),
            target: Some(button.target),
            say: button.label,
        })
        .collect()
}

/// The buttons of the headline: none in the past, where they would open the lists of now.
fn buttons(page: &Page<'_>) -> Vec<Button> {
    let catalog = page.catalog();
    let button = |label: String, target: Target, look: &'static str| Button {
        label,
        target,
        look,
        keycap: None,
    };
    let failing = page.now.map_or(0, |now| now.failing());
    let pods = || {
        (failing > 0).then(|| {
            let label = catalog.text_count(keys::FAILING_PODS, u64::from(failing), &[]);
            let target = Target::View(Screen::Pods, ListView::Failing);
            button(label, target, "")
        })
    };
    match page.story() {
        Story::Waiting | Story::Past(_) | Story::Unread { .. } => Vec::new(),
        Story::Calm | Story::Partly => {
            let events = Target::Kind {
                kind: kinds::events(),
                namespace: None,
            };
            vec![
                button(
                    catalog.text(keys::SEE_PODS),
                    Target::Screen(Screen::Pods),
                    "first",
                ),
                button(catalog.text(keys::SEE_EVENTS), events, ""),
            ]
        }
        // The title is the count: the button does not say it again.
        Story::Failing(_) => vec![button(
            catalog.text(keys::SEE_PODS),
            Target::View(Screen::Pods, ListView::Failing),
            "first",
        )],
        Story::Issue(issue) => {
            let why = Button {
                keycap: Some("w"),
                ..button(catalog.text(keys::WHY), Target::issue(issue), "first")
            };
            // The other issues are in their list, beside the chart.
            std::iter::once(why).chain(pods()).collect()
        }
    }
}

/// "Depuis 06:05, 2 h 41 min", or since when this app has seen it; `None` without a start.
fn started(page: &Page<'_>, issue: &Issue) -> Option<String> {
    let time = clock(page, issue.since?);
    let age = lasted(page, issue);
    let key = if issue.since_observed {
        keys::SEEN_SINCE
    } else {
        keys::SINCE
    };
    Some(
        page.catalog()
            .text_with(key, &[("time", &time), ("age", &age)]),
    )
}

/// The sentence of the cause, from the chain the issue carries.
fn cause_of(page: &Page<'_>, issue: &Issue) -> Option<String> {
    let document = issue.chain.as_deref()?;
    let node = crate::chain::cause(document)?;
    let now = page.view.frame.now;
    Some(page.catalog().cause_sentence(document, node, now))
}

/// "49 535 Pods sur 500 Nodes, aucun en échec.", in how many namespaces when the account
/// reads some of them only, or that there is no Node.
fn totals(page: &Page<'_>) -> String {
    let catalog = page.catalog();
    if page.no_nodes() {
        return catalog.text(keys::NO_NODES);
    }
    // The count of the top bar and of the list: with the Pods that ended.
    let pods = pods_text(catalog, page.now.map_or(0, |now| now.total()), None);
    if let Some(PodCoverage::Namespaces(some)) = page.fleet.map(|fleet| fleet.coverage) {
        // All is well in what this account reads, and the sentence says so.
        return catalog.text_count(keys::CALM_SUB_SEEN, u64::from(some), &[("pods", &pods)]);
    }
    let nodes = page
        .fleet
        .filter(|fleet| matches!(fleet.source, NodeSource::Read { .. }))
        .map(|fleet| fleet.seats.iter().flatten().count() as u64);
    match nodes {
        // One Node is in the top bar: the sentence has the words for several.
        Some(nodes) if nodes > 1 => catalog.text_with(
            keys::CALM_SUB,
            &[("pods", &pods), ("nodes", &catalog.count(nodes))],
        ),
        _ => catalog.text_with(keys::CALM_SUB_PODS, &[("pods", &pods)]),
    }
}

/// How a title stands in the width the picture leaves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// On one line, in the usual size.
    One,
    /// On one line, in the next size down.
    Smaller,
    /// On two lines, in that size again; a longer one ends with an ellipsis, and is whole in
    /// its tooltip.
    Two,
}

/// The width of the headline, small and usual.
const WIDTH: (f64, f64) = (446.0, 576.0);

/// How `title` stands in a window of `size`.
fn fit(title: &str, size: WindowClass) -> Fit {
    let width = size.pick(WIDTH.0, WIDTH.1);
    let fits = |font: f64| face_width(title, font, Face::Headline) <= width;
    if fits(size.pick(26.0, 30.0)) {
        Fit::One
    } else if fits(size.pick(23.0, 26.0)) {
        Fit::Smaller
    } else {
        Fit::Two
    }
}

/// Whether `cause` takes two lines in a small window: the buttons then come closer.
fn long(cause: &str) -> bool {
    ui_text_width(cause, 13.5, Weight::Regular) * 0.92 > WIDTH.0
}

/// How many lines `said` takes, as wide as the headline, in a window of `size`.
fn lines(said: &str, size: WindowClass) -> usize {
    let width = |words: &str| ui_text_width(words, size.pick(13.5, 14.5), Weight::Regular);
    let (mut lines, mut used) = (1, 0.0);
    for word in said.split_inclusive(' ') {
        if used > 0.0 && used + width(word.trim_end()) > size.pick(WIDTH.0, WIDTH.1) {
            lines += 1;
            used = 0.0;
        }
        used += width(word);
    }
    lines
}

/// The words of the title; a name with a hyphen stays whole, unless it is as long as a
/// line.
fn unbroken(title: &str) -> Element {
    // No key: a list has one on every element or on none, and a plain word is a text.
    let words = title.split_inclusive(' ').map(|word| {
        let name = word.trim_end();
        if name.contains(['-', '/', '.']) && name.chars().count() <= 24 {
            rsx! {
                span { class: "whole", "{name}" }
                if word.len() > name.len() {
                    " "
                }
            }
        } else {
            rsx! { "{word}" }
        }
    });
    rsx! {
        {words}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_title_takes_the_next_size_then_two_lines() {
        for size in [WindowClass::Small, WindowClass::Usual] {
            assert_eq!(fit("checkout-api redémarre en boucle", size), Fit::One);
            assert_eq!(fit("", size), Fit::One);
            // The longest sentence of the catalog, in German, on a long name.
            let long = "payment-reconciliation-worker ist fehlgeschlagen: \
                CreateContainerConfigError";
            assert_eq!(fit(long, size), Fit::Two);
        }
        let between = "invoice-renderer kann sein Image nicht laden";
        assert_eq!(fit(between, WindowClass::Usual), Fit::Smaller);
        assert_eq!(fit(between, WindowClass::Small), Fit::Two);
        // Two pixels over the room at the smaller size.
        let over = "checkout-api está aguardando um volume";
        assert_eq!(fit(over, WindowClass::Small), Fit::Two);
        // Drawn on 574 px of the 576, and on 581 where a letter advances by whole pixels.
        let edge = if cfg!(target_os = "linux") {
            Fit::Smaller
        } else {
            Fit::One
        };
        let title = "absent ne peut pas télécharger son image";
        assert_eq!(fit(title, WindowClass::Usual), edge);
    }
}
