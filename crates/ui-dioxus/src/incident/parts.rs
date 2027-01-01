//! The parts of the incident report: [`PARTS`] is their list, in the order of the text.
//!
//! **To add a part**: one line in [`PARTS`], the function that writes it, and its texts in the
//! locale files. Its box in the dialog, its title in the text, and the tests that no part can
//! carry a secret nor break the Markdown come with the line.
//!
//! A part says what it could not have (`missing`) in the text too: it never leaves it out in
//! silence. Its words go in as [`Words`], and the writer of kd-catalog hides what looks like a
//! secret in every one of them.

use kd_api::changes::Change;
use kd_api::detail::{ContainerStateView, ContainerView};
use kd_api::incident::{IncidentEvent, IncidentFacts, IncidentLine, IncidentLog};
use kd_api::issues::IssueSeverity;
use kd_api::usage::{Resource, UsageState};
use kd_api::usage_history::HistoryPoint;
use kd_api::view::SortColumn;
use kd_api::{ObjectKey, UnixMillis};
use kd_catalog::incident::{Block, Length, Line, LogText, Words, keys};
use kd_catalog::{Catalog, TextSegment};

use super::{IncidentUi, Readings};
use crate::changes::Tone;
use crate::issues::{duration, qualified};

/// What a part is written from.
pub struct Sheet<'a> {
    /// The language of the report.
    pub catalog: &'a Catalog,
    /// The report.
    pub report: &'a IncidentUi,
}

/// What a part says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Says {
    /// Its text. Without a block, it is not in the report, nor is its title.
    pub blocks: Vec<Block>,
    /// The small line under its name in the dialog.
    pub line: String,
    /// It should say more than it can: what it stands for could not be read, or is not there.
    pub missing: bool,
}

/// One part.
pub struct Part {
    /// Its name in the code: the box of the dialog is kept by it.
    pub id: &'static str,
    /// The key of its name, which is its title in the text.
    pub name: &'static str,
    /// It has its title in the text. The summary has none: it stands under the title of the
    /// report.
    pub titled: bool,
    /// Writes it.
    pub write: fn(&Sheet<'_>) -> Says,
}

/// The parts of the report, in order. This list is the only place that knows them all.
pub const PARTS: &[Part] = &[
    Part {
        id: "summary",
        name: keys::PART_SUMMARY,
        titled: false,
        write: summary,
    },
    Part {
        id: "why",
        name: keys::PART_WHY,
        titled: true,
        write: why,
    },
    Part {
        id: "changes",
        name: kd_catalog::changes::keys::BEFORE,
        titled: true,
        write: changes,
    },
    Part {
        id: "events",
        name: keys::PART_EVENTS,
        titled: true,
        write: events,
    },
    Part {
        id: "logs",
        name: keys::PART_LOGS,
        titled: true,
        write: logs,
    },
    Part {
        id: "usage",
        name: keys::PART_USAGE,
        titled: true,
        write: usage,
    },
    Part {
        id: "unseen",
        name: keys::PART_UNSEEN,
        titled: true,
        write: unseen,
    },
];

impl Sheet<'_> {
    /// The instant of the report.
    fn now(&self) -> UnixMillis {
        self.report.subject.at
    }

    /// `short` in the short report, `full` in the other.
    fn most(&self, short: usize, full: usize) -> usize {
        match self.report.length {
            Length::Short => short,
            Length::Full => full,
        }
    }

    /// A text of the app.
    fn text(&self, key: &str) -> Line {
        Line::text(self.catalog.text(key))
    }

    /// A text of the app, its values in code.
    fn with(&self, key: &str, values: &[(&str, &str)]) -> Line {
        line_of(self.catalog.text_segments(key, values))
    }

    /// A counted text of the app.
    fn count(&self, key: &str, count: usize, values: &[(&str, &str)]) -> String {
        self.catalog.text_count(key, count as u64, values)
    }

    /// "Cause : …", with the space of the language.
    fn pair(&self, label: Line, value: Line) -> Line {
        let between = self.catalog.text_with(
            kd_catalog::why::keys::LABEL_VALUE,
            &[("label", ""), ("value", "")],
        );
        let mut line = label;
        line.push_text(between);
        line.append(value);
        line
    }

    /// "18:31", "13/11 18:31".
    fn time(&self, at: UnixMillis) -> String {
        self.catalog.date_time(at, self.now())
    }

    /// "and 3 more".
    fn more(&self, left: usize) -> Line {
        Line::text(self.count(kd_catalog::issues::keys::MORE, left, &[]))
    }

    /// A part of one line that says why it has nothing.
    fn lacks(&self, text: Line, line: &str) -> Says {
        Says {
            blocks: vec![Block::Lines(vec![text])],
            line: self.catalog.text(line),
            missing: true,
        }
    }

    /// The container that fails, once the host answered.
    fn container(&self) -> Option<(&ObjectKey, &ContainerView)> {
        let container = self.report.facts.as_deref()?.container.as_deref()?;
        Some((&container.pod, &container.view))
    }
}

/// The words of the app as they are, the values in code.
fn line_of(segments: Vec<TextSegment>) -> Line {
    let words = segments.into_iter().map(|segment| {
        if segment.mono {
            Words::Value(segment.text)
        } else {
            Words::Text(segment.text)
        }
    });
    Line(words.collect())
}

/// One value.
fn value(text: impl Into<String>) -> Line {
    Line(vec![Words::Value(text.into())])
}

/// "Deployment `web/api`".
fn object(kind: &str, name: String) -> Line {
    let mut line = Line::text(kind);
    line.push_text(" ");
    line.push_value(name);
    line
}

// ---------------------------------------------------------------- the summary

/// What happens, since when, for how long, where, why, and to how many objects.
fn summary(sheet: &Sheet<'_>) -> Says {
    let subject = &sheet.report.subject;
    let catalog = sheet.catalog;
    let mut items = Vec::new();
    let cause = object(&subject.root.kind, qualified(&subject.root.key));
    match &subject.affected {
        Some(affected) => {
            let label = sheet.text(subject.root.label());
            items.push(sheet.pair(label, cause));
            let label = sheet.text(kd_catalog::why::keys::AFFECTED);
            let text = crate::issues::affected_text(catalog, affected);
            items.push(sheet.pair(label, Line::text(text)));
            if sheet.report.length == Length::Full && !affected.sample.is_empty() {
                items.push(sheet.pair(sheet.text(keys::OBJECTS), names(sheet, affected)));
            }
        }
        None => {
            items.push(cause);
            if let Some(state) = &subject.cause.state {
                items.push(sheet.pair(sheet.text(keys::STATE), value(state)));
            }
        }
    }
    items.extend(container_line(sheet));
    Says {
        blocks: vec![
            Block::Lines(vec![state_line(sheet), place_line(sheet)]),
            Block::Items(items),
        ],
        line: catalog.text(keys::SUMMARY_LINE),
        missing: false,
    }
}

/// "**Ongoing** · Critical · since 2026-11-13 18:59 · 2h 48m".
fn state_line(sheet: &Sheet<'_>) -> Line {
    let subject = &sheet.report.subject;
    let catalog = sheet.catalog;
    let state = if subject.ended.is_some() {
        kd_catalog::issues::keys::RESOLVED
    } else {
        keys::ONGOING
    };
    let mut parts = vec![Line(vec![Words::Strong(catalog.text(state))])];
    if let Some(severity) = subject.severity {
        parts.push(sheet.text(match severity {
            IssueSeverity::Critical => kd_catalog::why::keys::CRITICAL,
            IssueSeverity::NeedsAttention => kd_catalog::why::keys::ATTENTION,
            IssueSeverity::Watching => kd_catalog::issues::keys::WATCHING,
        }));
    }
    let since = subject.since.map(|since| catalog.incident_time(since));
    let ended = subject.ended.map(|ended| catalog.incident_time(ended));
    let said = |key: &str, values: &[(&str, &str)]| Line::text(catalog.text_with(key, values));
    parts.extend(match (&since, &ended) {
        (Some(from), Some(to)) => Some(said(keys::FROM_TO, &[("from", from), ("to", to)])),
        (None, Some(time)) => Some(said(
            kd_catalog::issues::keys::CLEARED_AT,
            &[("time", time)],
        )),
        (Some(time), None) if subject.since_observed => Some(said(
            kd_catalog::issues::keys::SEEN_SINCE,
            &[("time", time)],
        )),
        (Some(time), None) => Some(said(kd_catalog::why::keys::SINCE, &[("time", time)])),
        (None, None) => None,
    });
    if let Some(since) = subject.since {
        parts.push(Line::text(duration(sheet.report.end() - since)));
    }
    Line::joined(parts)
}

/// "Context `prod` · namespace `web` · times in UTC+1".
fn place_line(sheet: &Sheet<'_>) -> Line {
    let subject = &sheet.report.subject;
    let catalog = sheet.catalog;
    let mut parts = Vec::new();
    if let Some(context) = &subject.context {
        parts.push(sheet.with(keys::CONTEXT, &[("context", context)]));
    }
    if let Some(namespace) = &subject.cause.key.namespace {
        parts.push(sheet.with(keys::NAMESPACE, &[("namespace", namespace)]));
    }
    // The clocks may have changed since the start.
    let after = catalog.utc_offset(subject.at);
    let before = subject.since.map(|since| catalog.utc_offset(since));
    let zone = match before {
        Some(before) if before != after => {
            catalog.text_with(keys::ZONE_CHANGE, &[("before", &before), ("after", &after)])
        }
        _ => after,
    };
    parts.push(Line::text(
        catalog.text_with(keys::ZONE, &[("zone", &zone)]),
    ));
    Line::joined(parts)
}

/// The first objects a problem touches, by name.
fn names(sheet: &Sheet<'_>, affected: &kd_api::issues::Affected) -> Line {
    let mut line = Line::default();
    for (index, key) in affected.sample.iter().enumerate() {
        if index > 0 {
            line.push_text(", ");
        }
        line.push_value(qualified(key));
    }
    let left = (affected.count as usize).saturating_sub(affected.sample.len());
    if left > 0 {
        line.push_text(" ");
        line.append(sheet.more(left));
    }
    line
}

/// "Container `api`: 36 restarts, last stop OOMKilled (code 137) at 21:43".
fn container_line(sheet: &Sheet<'_>) -> Option<Line> {
    let (_, container) = sheet.container()?;
    let mut parts = Vec::new();
    if container.restart_count > 0 {
        let restarts = container.restart_count as usize;
        parts.push(Line::text(sheet.count(keys::RESTARTS, restarts, &[])));
    }
    if let Some(end) = &container.last_terminated {
        let reason = end.reason.as_deref().unwrap_or("Error");
        let code = end.exit_code.to_string();
        let time = end.finished_at.map(|at| sheet.time(at));
        let mut values = vec![("reason", reason), ("code", code.as_str())];
        let key = match &time {
            Some(time) => {
                values.push(("time", time));
                keys::LAST_END
            }
            None => keys::LAST_END_UNDATED,
        };
        parts.push(Line::text(sheet.catalog.text_with(key, &values)));
    } else if let ContainerStateView::Waiting {
        reason: Some(reason),
        ..
    }
    | ContainerStateView::Terminated {
        reason: Some(reason),
        ..
    } = &container.state
    {
        parts.push(Line::text(reason.clone()));
    }
    let mut said = Line::default();
    for part in parts {
        if !said.0.is_empty() {
            said.push_text(", ");
        }
        said.append(part);
    }
    if said.0.is_empty() {
        return None;
    }
    let label = sheet.with(keys::CONTAINER, &[("container", &container.name)]);
    Some(sheet.pair(label, said))
}

// ---------------------------------------------------------------- the why

/// The steps of the "Why?", the cause first.
fn why(sheet: &Sheet<'_>) -> Says {
    let Some(chain) = &sheet.report.subject.chain else {
        return sheet.lacks(sheet.text(keys::WHY_UNREAD), keys::NOT_READ);
    };
    let steps = chain.copy.lines.iter();
    let steps = steps.filter(|line| matches!(line, kd_catalog::CopyLine::Node(_)));
    let outcome = chain.outcome.iter();
    Says {
        line: sheet.count(keys::STEPS, steps.count(), &[]),
        blocks: outcome
            .map(|outcome| Block::Lines(vec![Line::text(outcome.clone())]))
            .chain([Block::Chain(Box::new(chain.copy.clone()))])
            .collect(),
        missing: false,
    }
}

// ---------------------------------------------------------------- what changed just before

/// What changed around the start of the problem, the last first, without the problem itself.
fn changes(sheet: &Sheet<'_>) -> Says {
    let Some(list) = sheet.report.changes.as_deref() else {
        return sheet.lacks(sheet.text(keys::CHANGES_UNREAD), keys::READING);
    };
    let others: Vec<&Change> = list
        .changes()
        .filter(|change| Some(change.id) != list.current)
        .collect();
    if others.is_empty() {
        let nothing = crate::changes::nothing(sheet.catalog, list, None).unwrap_or_default();
        return Says {
            blocks: vec![Block::Lines(vec![Line::text(nothing)])],
            line: sheet.catalog.text(keys::CHANGES_NONE),
            missing: false,
        };
    }
    let most = sheet.most(6, 40);
    let mut items: Vec<Line> = others
        .iter()
        .take(most)
        .map(|change| change_line(sheet, change))
        .collect();
    if others.len() > most {
        items.push(sheet.more(others.len() - most));
    }
    Says {
        blocks: vec![Block::Items(items)],
        line: shown_of(sheet, keys::CHANGES, others.len().min(most), others.len()),
        missing: false,
    }
}

/// "18:57 · api moves to version 12, image `2.4.0`, was `2.3.9`".
fn change_line(sheet: &Sheet<'_>, change: &Change) -> Line {
    let mut line = Line::text(sheet.time(change.at));
    line.push_text(" · ");
    let more = crate::changes::more(sheet.catalog, change);
    let parts = crate::changes::what(sheet.catalog, change);
    let between = (!more.is_empty()).then(|| Words::Text(", ".to_string()));
    let words = |part: crate::changes::Part| match part.tone {
        Tone::Mono => Words::Value(part.text),
        // The image before, among the words around it.
        Tone::Was if !part.text.contains(' ') => Words::Value(part.text),
        _ => Words::Text(part.text),
    };
    line.0.extend(parts.into_iter().map(words));
    line.0.extend(between);
    line.0.extend(more.into_iter().map(words));
    line
}

/// "4 changes", or "6 of 14" when they are not all in the text.
fn shown_of(sheet: &Sheet<'_>, counted: &str, shown: usize, total: usize) -> String {
    if shown == total {
        return sheet.count(counted, total, &[]);
    }
    let count = |count: usize| sheet.catalog.count(count as u64);
    let (shown, total) = (count(shown), count(total));
    sheet
        .catalog
        .text_with(keys::SOME, &[("shown", &shown), ("total", &total)])
}

// ---------------------------------------------------------------- the events

/// The warnings of the cluster about the objects of the problem, the newest first.
fn events(sheet: &Sheet<'_>) -> Says {
    let Some(facts) = sheet.report.facts.as_deref() else {
        return sheet.lacks(sheet.text(keys::EVENTS_UNREAD), keys::READING);
    };
    let total = facts.events.len() + facts.more_events as usize;
    if total == 0 && (facts.events_refused || facts.events_failed) {
        let unread = crate::issues::events_unread(sheet.catalog, facts.events_refused);
        return sheet.lacks(Line::text(unread), keys::NOT_READ);
    }
    if total == 0 {
        return Says {
            blocks: vec![Block::Lines(vec![sheet.text(keys::EVENTS_NONE)])],
            line: sheet.catalog.text(keys::NONE),
            missing: false,
        };
    }
    let shown = facts.events.len().min(sheet.most(5, 20));
    let mut items: Vec<Line> = facts.events[..shown]
        .iter()
        .map(|event| event_line(sheet, event))
        .collect();
    if total > shown {
        items.push(sheet.more(total - shown));
    }
    Says {
        blocks: vec![Block::Items(items)],
        line: shown_of(sheet, keys::EVENTS, shown, total),
        missing: false,
    }
}

/// "21:43 · BackOff ×37 · Pod `api-0` and 2 others: Back-off restarting failed container".
fn event_line(sheet: &Sheet<'_>, event: &IncidentEvent) -> Line {
    let mut parts = vec![Line::text(sheet.time(event.last_at))];
    let mut reason = Line::text(event.reason.clone().unwrap_or_default());
    if event.count > 1 {
        let count = sheet.catalog.count(u64::from(event.count));
        reason.push_text(format!(" ×{count}"));
    }
    if event.reason.is_some() || event.count > 1 {
        parts.push(reason);
    }
    let mut about = object(&event.kind, event.name.clone());
    if event.objects > 1 {
        let others = event.objects as usize - 1;
        about.push_text(format!(" {}", sheet.count(keys::OTHERS, others, &[])));
    }
    parts.push(match &event.message {
        Some(message) => sheet.pair(about, Line(vec![Words::Said(message.clone())])),
        None => about,
    });
    Line::joined(parts)
}

// ---------------------------------------------------------------- the logs

/// The last lines of the container that fails, of the run that crashed when there is one.
fn logs(sheet: &Sheet<'_>) -> Says {
    let Some(facts) = sheet.report.facts.as_deref() else {
        return sheet.lacks(sheet.text(keys::LOG_READING), keys::READING);
    };
    let container = sheet.container();
    let name = container.map_or("", |(_, container)| container.name.as_str());
    match (&facts.log, container) {
        (IncidentLog::NoContainer, _) | (_, None) => {
            sheet.lacks(sheet.text(keys::LOG_NO_CONTAINER), keys::NO_CONTAINER)
        }
        (IncidentLog::Reading, _) => sheet.lacks(sheet.text(keys::LOG_READING), keys::READING),
        (IncidentLog::NotStarted { reason }, _) => {
            let mut values = vec![("container", name)];
            let key = match reason {
                Some(reason) => {
                    values.push(("reason", reason));
                    keys::LOG_NOT_STARTED_REASON
                }
                None => keys::LOG_NOT_STARTED,
            };
            sheet.lacks(sheet.with(key, &values), keys::NOT_STARTED)
        }
        (IncidentLog::Failed { code, params }, _) => {
            let reason = sheet.catalog.message(*code, params, sheet.now());
            let text = sheet
                .catalog
                .text_with(keys::LOG_FAILED, &[("reason", &reason)]);
            sheet.lacks(Line::text(text), keys::NOT_READ)
        }
        (IncidentLog::Read { lines, .. }, _) if lines.is_empty() => Says {
            blocks: vec![Block::Lines(vec![
                sheet.with(keys::LOG_EMPTY, &[("container", name)]),
            ])],
            line: sheet.catalog.text(keys::NONE),
            missing: false,
        },
        (
            IncidentLog::Read {
                previous, lines, ..
            },
            Some((pod, _)),
        ) => log_lines(sheet, facts, pod, name, *previous, lines),
    }
}

/// The lines read, the last ones of them in the short report.
fn log_lines(
    sheet: &Sheet<'_>,
    facts: &IncidentFacts,
    pod: &ObjectKey,
    container: &str,
    previous: bool,
    lines: &[IncidentLine],
) -> Says {
    debug_assert!(facts.container.is_some());
    let shown = lines.len().min(sheet.most(20, usize::MAX));
    let total = sheet.catalog.count(lines.len() as u64);
    let run = sheet.catalog.text(if previous {
        keys::PREVIOUS_RUN
    } else {
        keys::CURRENT_RUN
    });
    let whole = shown == lines.len();
    let counted = |some: &str| {
        if whole {
            sheet.count(keys::LINES, shown, &[])
        } else {
            sheet.count(some, shown, &[("total", &total)])
        }
    };
    let mut head = sheet.with(
        keys::LOG_OF,
        &[("container", container), ("pod", &pod.name)],
    );
    head.push_text(format!(", {run}, {}", counted(keys::LAST_LINES)));
    let log = lines[lines.len() - shown..]
        .iter()
        .map(|line| log_line(sheet, line))
        .collect();
    Says {
        blocks: vec![Block::Lines(vec![head]), Block::Log(log)],
        line: format!("{}, {run}", counted(keys::SOME_LINES)),
        missing: false,
    }
}

/// "21:42:58 WARN heap 402 MiB", with the day when it is another one.
fn log_line(sheet: &Sheet<'_>, line: &IncidentLine) -> LogText {
    let time = line.at.map(|at| {
        let day = sheet.time(at);
        let day = day.strip_suffix(&sheet.catalog.time(at)).unwrap_or("");
        format!("{day}{} ", sheet.catalog.time_seconds(at))
    });
    LogText {
        text: format!("{}{}", time.unwrap_or_default(), line.text),
        hidden: line.hidden,
    }
}

// ---------------------------------------------------------------- CPU and memory

/// The CPU and memory of the Pod that fails: before, at the highest, at the end.
fn usage(sheet: &Sheet<'_>) -> Says {
    let Some(facts) = sheet.report.facts.as_deref() else {
        return sheet.lacks(sheet.text(keys::USAGE_UNREAD), keys::READING);
    };
    if facts.container.is_none() {
        return sheet.lacks(sheet.text(keys::USAGE_NO_CONTAINER), keys::NO_CONTAINER);
    }
    if matches!(facts.log, IncidentLog::NotStarted { .. }) {
        return sheet.lacks(sheet.text(keys::USAGE_NOT_STARTED), keys::NOTHING_MEASURED);
    }
    let Some(readings) = sheet.report.readings.as_deref() else {
        return sheet.lacks(sheet.text(keys::USAGE_UNREAD), keys::READING);
    };
    if readings.points.is_empty() {
        if readings.asked.is_some() {
            return sheet.lacks(sheet.text(keys::USAGE_UNREAD), keys::READING);
        }
        let why = match (&readings.failed, readings.state) {
            (Some((code, params)), _) => sheet.catalog.message(*code, params, sheet.now()),
            (None, UsageState::NotServed) => {
                sheet.catalog.text(kd_catalog::usage::keys::NOT_SERVED)
            }
            (None, UsageState::Forbidden) => sheet.catalog.text(kd_catalog::usage::keys::FORBIDDEN),
            _ => sheet.catalog.text(keys::USAGE_NONE),
        };
        return sheet.lacks(Line::text(why), keys::NOTHING_MEASURED);
    }
    let mut head = vec![object("Pod", readings.pod.name.clone())];
    // What was before the first reading is not known.
    let first = readings.points.first().map(|point| point.at);
    if let (Some(first), Some(since)) = (first, sheet.report.subject.since)
        && first > since
    {
        let time = sheet.time(first);
        let since = sheet
            .catalog
            .text_with(kd_catalog::usage::keys::SINCE, &[("time", &time)]);
        head.push(Line::text(since));
    }
    let mut lines = vec![Line::joined(head)];
    if let Some((code, params)) = &readings.failed {
        let why = sheet.catalog.message(*code, params, sheet.now());
        lines.push(Line::text(why));
    }
    let items = [Resource::Memory, Resource::Cpu]
        .into_iter()
        .filter_map(|resource| amounts(sheet, readings, resource))
        .collect();
    Says {
        blocks: vec![Block::Lines(lines), Block::Items(items)],
        line: sheet.count(keys::READINGS, readings.points.len(), &[]),
        missing: false,
    }
}

/// "Memory: 188 Mi at 18:58, 511 Mi at 19:02 (highest), 342 Mi at 21:46 · limit 512 Mi".
fn amounts(sheet: &Sheet<'_>, readings: &Readings, resource: Resource) -> Option<Line> {
    let catalog = sheet.catalog;
    let measured: Vec<(UnixMillis, u32)> = readings
        .points
        .iter()
        .filter_map(|point: &HistoryPoint| Some((point.at, point.of(resource)?)))
        .collect();
    let first = *measured.first()?;
    let last = *measured.last()?;
    // The first time it was that high.
    let highest = measured.iter().fold(
        first,
        |best, point| if point.1 > best.1 { *point } else { best },
    );
    let amount = |amount: u32| crate::ui::usage::full(catalog, resource, amount);
    let mut said: Vec<String> = Vec::new();
    let mut told: Vec<UnixMillis> = Vec::new();
    for (at, used) in [first, highest, last] {
        if told.contains(&at) {
            continue;
        }
        told.push(at);
        let key = if at == highest.0 && measured.len() > 1 {
            keys::HIGHEST_AT
        } else {
            keys::AT
        };
        let values = [("value", amount(used)), ("time", sheet.time(at))];
        let values = values.each_ref().map(|(name, text)| (*name, text.as_str()));
        said.push(catalog.text_with(key, &values));
    }
    let limit = match readings.meters.and_then(|meters| meters.of(resource).limit) {
        Some(limit) => catalog.text_with(keys::LIMIT, &[("value", &amount(limit))]),
        None => catalog.text(kd_catalog::usage::keys::NO_LIMIT),
    };
    let label = Line::text(catalog.column(match resource {
        Resource::Cpu => SortColumn::Cpu,
        Resource::Memory => SortColumn::Memory,
    }));
    // Without a measure of the Pod, nobody read its limits.
    let mut text = said.join(", ");
    if readings.meters.is_some() {
        text.push_str(" · ");
        text.push_str(&limit);
    }
    Some(sheet.pair(label, Line::text(text)))
}

// ---------------------------------------------------------------- what the app did not see

/// The times nobody watched, the sources that were refused or not read, what was left out.
fn unseen(sheet: &Sheet<'_>) -> Says {
    let catalog = sheet.catalog;
    let mut items = Vec::new();
    if let Some(list) = sheet.report.changes.as_deref() {
        items.extend(list.gaps().map(|gap| {
            let text = crate::changes::gap_text(catalog, gap, sheet.now());
            Line::text(crate::changes::joined(&text))
        }));
        // The first line is the period, which the part of the changes says.
        let ending = crate::changes::ending(catalog, list).into_iter().skip(1);
        items.extend(ending.map(Line::text));
    }
    items.extend(sheet.report.subject.unread.iter().map(|unread| {
        let unread = std::slice::from_ref(unread);
        Line::text(crate::issues::not_read(catalog, unread))
    }));
    let line = match items.len() {
        0 => catalog.text(keys::NOTHING_MISSING),
        points => sheet.count(keys::POINTS, points, &[]),
    };
    Says {
        blocks: vec![Block::Items(items)],
        line,
        missing: false,
    }
}
