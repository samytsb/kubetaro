//! The incident report (Y1 to Y9 of `docs/behaviour.md`), without drawing: the problem it is
//! about, what it waits for, the choices of its dialog, and the text ([`write`]). It is drawn
//! by [`crate::ui::incident`].
//!
//! - It shows one instant: what the app holds when the dialog opens ([`Subject`]), then each
//!   answer of the host once ([`followed`]). Nothing moves in it afterwards: what the user
//!   reads is what is copied.
//! - Its parts are one list, [`parts::PARTS`]. The text, the boxes of the dialog and the tests
//!   all read it.
//! - Every text of the cluster loses what looks like a secret in [`Catalog::write_incident`].
//!   No type here can hold a value of a Secret.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kd_api::changes::{ChangeFocus, ChangeList, ChangeQuery};
use kd_api::codes::{Code, Params};
use kd_api::incident::{IncidentFacts, IncidentObject, IncidentRequest};
use kd_api::issues::{
    Affected, Issue, IssueList, IssueObject, IssueSeverity, IssueSource, ResolvedIssue,
};
use kd_api::overview::OverviewRange;
use kd_api::time::DurationMillis;
use kd_api::usage::{Meters, UsageSnapshot, UsageState};
use kd_api::usage_history::HistoryPoint;
use kd_api::{Command, Kind, ObjectKey, UnixMillis};
use kd_catalog::incident::{Length, Report, Section, Written};
use kd_catalog::{Catalog, CopyChain, Locale};

use crate::issues::RootCause;
use crate::source::HostData;
use crate::state::UiState;
use crate::usage_history::{Asked, Series};

pub mod parts;

/// How long before the start of a problem its CPU and memory are looked at.
const USAGE_BEFORE_MS: DurationMillis = 10 * 60_000;

/// How long after the end of a problem that is over.
const USAGE_AFTER_MS: DurationMillis = 5 * 60_000;

// ---------------------------------------------------------------- what it is about

/// The problem of a report, as it was when the dialog opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    /// When it opened: every time of the report is told from there.
    pub at: UnixMillis,
    /// The language it opened in: the report stays in it, its title and its chain are written
    /// already.
    pub language: Locale,
    /// The sentence of the problem.
    pub title: String,
    /// How bad it is; `None` for an object that fails without a problem of its own.
    pub severity: Option<IssueSeverity>,
    /// Since when, if known.
    pub since: Option<UnixMillis>,
    /// The app saw it then: the cluster gives no time.
    pub since_observed: bool,
    /// When it was over.
    pub ended: Option<UnixMillis>,
    /// The short name of the context, without the account some tools put in it.
    pub context: Option<String>,
    /// The host and port of the server: hidden wherever the cluster wrote it.
    pub server: Option<String>,
    /// The object of the problem, or the one that fails.
    pub cause: IssueObject,
    /// The cause that its "Why?" ends on, as the pane of the problem names it.
    pub root: RootCause,
    /// The objects it touches; `None` for an object that fails without a problem of its own.
    pub affected: Option<Affected>,
    /// Its "Why?", as "Copy chain" writes it; `None` when the app does not hold it.
    pub chain: Option<Chain>,
    /// The sources of the problems this account may not read.
    pub unreadable: Vec<IssueSource>,
    /// The failure whose changes are asked for.
    pub focus: ChangeFocus,
    /// The objects whose warnings and logs are asked for.
    pub objects: Vec<IncidentObject>,
}

/// The "Why?" of a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    /// The line that says there is no anomaly, when that is what it found.
    pub outcome: Option<String>,
    /// Its steps.
    pub copy: CopyChain,
}

/// What every subject takes from the window.
pub struct Around<'a> {
    /// The language of the texts.
    pub catalog: &'a Catalog,
    /// The instant.
    pub now: UnixMillis,
    /// The context open.
    pub context: Option<&'a kd_shell::contexts::ContextEntry>,
    /// The problems of the cluster.
    pub issues: Option<&'a IssueList>,
    /// The Kubernetes name of a kind.
    pub kind_name: &'a dyn Fn(Kind) -> String,
}

impl Subject {
    /// The report of `issue`, `resolved` when it is over; `chain` is its "Why?".
    pub fn of_issue(
        around: &Around<'_>,
        issue: &Issue,
        resolved: Option<&ResolvedIssue>,
        chain: Option<Chain>,
    ) -> Subject {
        let chained = issue.chain.iter().flat_map(|chain| &chain.nodes);
        let mut objects = vec![IncidentObject {
            key: issue.cause.key.clone(),
            kind: issue.cause.kind.clone(),
        }];
        for key in issue
            .affected
            .sample
            .iter()
            .chain(chained.map(|node| &node.object))
        {
            if objects.iter().all(|object| object.key != *key) {
                objects.push(IncidentObject {
                    key: key.clone(),
                    kind: (around.kind_name)(key.kind),
                });
            }
        }
        Subject {
            at: around.now,
            language: around.catalog.locale(),
            title: crate::issues::title(around.catalog, issue, around.now),
            severity: Some(issue.severity),
            since: issue.since,
            since_observed: issue.since_observed,
            ended: resolved.map(|resolved| resolved.cleared_at),
            context: around.context_name(),
            server: around.context.map(|context| context.server.clone()),
            cause: issue.cause.clone(),
            root: crate::issues::root_cause(issue),
            affected: Some(issue.affected.clone()),
            chain,
            unreadable: around.unreadable(),
            focus: crate::changes::failure_of_issue(issue, around.now),
            objects,
        }
    }

    /// The report of an object that fails without a problem of its own. `focus` is the
    /// failure the host records for it: its workload, for a Pod.
    pub fn of_object(
        around: &Around<'_>,
        key: &ObjectKey,
        state: Option<String>,
        focus: ChangeFocus,
        chain: Option<Chain>,
    ) -> Subject {
        let kind = (around.kind_name)(key.kind);
        let title = around.catalog.text_with(
            kd_catalog::issues::keys::TITLE_UNKNOWN,
            &[("kind", &kind), ("name", &key.name)],
        );
        let mut objects = vec![IncidentObject {
            key: key.clone(),
            kind: kind.clone(),
        }];
        if focus.object != *key {
            objects.push(IncidentObject {
                kind: (around.kind_name)(focus.object.kind),
                key: focus.object.clone(),
            });
        }
        Subject {
            at: around.now,
            language: around.catalog.locale(),
            title: crate::text::display_safe(&title).into_owned(),
            severity: None,
            since: None,
            since_observed: false,
            ended: None,
            context: around.context_name(),
            server: around.context.map(|context| context.server.clone()),
            root: RootCause {
                key: key.clone(),
                kind: kind.clone(),
                probable: false,
            },
            cause: IssueObject {
                key: key.clone(),
                kind,
                state,
                message: None,
                message_at: None,
            },
            affected: None,
            chain,
            unreadable: around.unreadable(),
            focus,
            objects,
        }
    }
}

impl Around<'_> {
    fn context_name(&self) -> Option<String> {
        self.context
            .map(|context| without_account(&context.short_name).to_string())
    }

    fn unreadable(&self) -> Vec<IssueSource> {
        self.issues
            .map(|issues| issues.unreadable.clone())
            .unwrap_or_default()
    }
}

/// The name of a context that `oc login` wrote (`project/server:port/account`) without its
/// account; any other name as it is.
fn without_account(name: &str) -> &str {
    let mut parts = name.split('/');
    let (project, server, account) = (parts.next(), parts.next(), parts.next());
    let port = server
        .and_then(|server| server.rsplit_once(':'))
        .map(|(_, port)| port);
    let written_by_oc = project.is_some()
        && account.is_some()
        && parts.next().is_none()
        && port.is_some_and(|port| port.parse::<u16>().is_ok());
    match name.rfind('/') {
        Some(end) if written_by_oc => &name[..end],
        _ => name,
    }
}

/// The problem that `key` is the cause of, else one it is touched by, open or watched.
pub fn issue_about<'a>(issues: Option<&'a IssueList>, key: &ObjectKey) -> Option<&'a Issue> {
    let all = || {
        issues
            .into_iter()
            .flat_map(|list| list.open.iter().chain(&list.watching))
    };
    all()
        .find(|issue| issue.cause.key == *key)
        .or_else(|| all().find(|issue| issue.affected.sample.contains(key)))
}

// ---------------------------------------------------------------- the dialog

/// What the dialog says under its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// "Copied to the clipboard".
    Copied,
    /// The file could not be written, and why.
    NotSaved(String),
}

/// The CPU and memory of the Pod of the container that fails.
#[derive(Debug, Clone, PartialEq)]
pub struct Readings {
    /// Its Pod.
    pub pod: ObjectKey,
    /// The readings of metrics-server, then those of Prometheus with them once they are there.
    pub points: Vec<HistoryPoint>,
    /// What it asks for and may take, when it was measured.
    pub meters: Option<Meters>,
    /// Where the readings of the cluster stand.
    pub state: UsageState,
    /// The question to the Prometheus the user picked, until it is answered.
    pub asked: Option<Asked>,
    /// Why that Prometheus could not be read.
    pub failed: Option<(Code, Params)>,
}

/// The dialog, while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct IncidentUi {
    /// Its number: the answers of the host carry it.
    pub id: u64,
    /// The problem.
    pub subject: Arc<Subject>,
    /// What the user typed. Kept here only: it goes with the dialog.
    pub notes: String,
    /// "Short" or "Full".
    pub length: Length,
    /// The parts the user took out, by [`parts::Part::id`].
    pub without: BTreeSet<&'static str>,
    /// The warnings, the container and its log, as the host answered.
    pub facts: Option<Arc<IncidentFacts>>,
    /// What changed around the failure: the first answer, not the ones that follow.
    pub changes: Option<Arc<ChangeList>>,
    /// The CPU and memory, once the container is known.
    pub readings: Option<Arc<Readings>>,
    /// What the dialog just did.
    pub said: Option<Said>,
    /// The field of the notes has the focus: Escape leaves it first.
    pub typing: bool,
}

/// The number of the last report opened by this app.
static LAST: AtomicU64 = AtomicU64::new(0);

impl IncidentUi {
    /// A dialog that just opened on `subject`.
    pub fn new(subject: Subject) -> IncidentUi {
        IncidentUi {
            id: LAST.fetch_add(1, Ordering::Relaxed) + 1,
            subject: Arc::new(subject),
            notes: String::new(),
            length: Length::default(),
            without: BTreeSet::new(),
            facts: None,
            changes: None,
            readings: None,
            said: None,
            typing: false,
        }
    }

    /// The end of what it looks at: the end of the problem, or the instant it opened.
    fn end(&self) -> UnixMillis {
        self.subject.ended.unwrap_or(self.subject.at)
    }
}

/// Ticks or unticks a part.
pub fn toggle(ui: &mut UiState, part: &'static str) {
    if let Some(report) = &mut ui.incident {
        if !report.without.remove(part) {
            report.without.insert(part);
        }
        report.said = None;
    }
}

/// "Short" or "Full".
pub fn set_length(ui: &mut UiState, length: Length) {
    if let Some(report) = &mut ui.incident {
        report.length = length;
        report.said = None;
    }
}

/// Keeps what the user typed.
pub fn set_notes(ui: &mut UiState, notes: String) {
    if let Some(report) = &mut ui.incident {
        report.notes = notes;
        report.said = None;
    }
}

// ---------------------------------------------------------------- what is asked for

/// The command to send for the report open, when the host was last asked for `sent` (the
/// context generation of the time and the number of the report), and what is then in force:
/// one question for each report, and one word when the dialog closes.
pub fn due(
    sent: Option<(u64, u64)>,
    context_gen: u64,
    report: Option<&IncidentUi>,
) -> Option<(Command, Option<(u64, u64)>)> {
    match report {
        Some(report) if sent != Some((context_gen, report.id)) => {
            let subject = &report.subject;
            let request = IncidentRequest::Ask {
                id: report.id,
                objects: subject.objects.clone(),
                since: subject.since,
                until: subject.ended,
            };
            Some((
                Command::Incident { request },
                Some((context_gen, report.id)),
            ))
        }
        Some(_) => None,
        None => sent.map(|_| {
            let request = IncidentRequest::Leave;
            (Command::Incident { request }, None)
        }),
    }
}

/// The changes the report waits for: the ones around its failure, asked for as the page
/// "What changed" does, until the first answer.
pub fn changes_wanted(ui: &UiState) -> Option<ChangeQuery> {
    let report = ui.incident.as_deref()?;
    report.changes.is_none().then(|| ChangeQuery {
        focus: Some(report.subject.focus.clone()),
        ..ChangeQuery::default()
    })
}

/// The past usage the report waits for, when the user picked a Prometheus.
pub fn usage_wanted(ui: &UiState) -> Option<Asked> {
    ui.incident.as_deref()?.readings.as_deref()?.asked.clone()
}

/// Whether the question about the changes in force is the one of `failure`. When a report
/// opens and it is not, the changes held are those of another question: they go.
pub fn asks_around(data: &HostData, failure: &ChangeFocus) -> bool {
    data.changes_sent
        .as_ref()
        .and_then(|(_, query)| query.focus.as_ref())
        .is_some_and(|focus| focus.object == failure.object)
}

/// The report with what `data` holds for it now; `None` when nothing is new. Each answer is
/// taken once.
pub fn followed(ui: &UiState, data: &HostData, usage: &UsageSnapshot) -> Option<IncidentUi> {
    let report = ui.incident.as_deref()?;
    let mut next = report.clone();
    let mut news = false;
    if let Some(facts) = data.incident.as_deref()
        && facts.id == report.id
        && report.facts.as_deref() != Some(facts)
    {
        next.facts = Some(Arc::new(facts.clone()));
        news = true;
    }
    if report.changes.is_none()
        && asks_around(data, &report.subject.focus)
        && let Some(list) = data.changes.as_deref()
        && list.query.focus.as_ref().map(|focus| &focus.object)
            == Some(&report.subject.focus.object)
    {
        next.changes = Some(Arc::new(list.clone()));
        news = true;
    }
    let container = (next.facts.as_deref()).and_then(|facts| facts.container.as_deref());
    match (next.readings.as_deref(), container) {
        (None, Some(container)) => {
            let readings = readings_of(&next, &container.pod, ui, usage);
            next.readings = Some(Arc::new(readings));
            news = true;
        }
        (Some(readings), _) if readings.asked.is_some() => {
            if let Some(readings) = with_past(&next, readings, data, usage) {
                next.readings = Some(Arc::new(readings));
                news = true;
            }
        }
        _ => {}
    }
    news.then_some(next)
}

/// The readings the app holds for `pod`, and what to ask the Prometheus of the context.
fn readings_of(
    report: &IncidentUi,
    pod: &ObjectKey,
    ui: &UiState,
    usage: &UsageSnapshot,
) -> Readings {
    let held = usage.pods.get(pod);
    let points = held.map_or(&[][..], |held| &held.points);
    let mut readings = Readings {
        pod: pod.clone(),
        points: Series::live(points, usage).points,
        meters: held.map(|held| held.meters),
        state: usage.pods_state,
        asked: ui.prometheus.clone().map(|prometheus| Asked {
            key: pod.clone(),
            range: range_of(report),
            prometheus,
        }),
        failed: None,
    };
    keep_around(report, &mut readings.points);
    readings
}

/// The shortest period that covers the whole problem.
fn range_of(report: &IncidentUi) -> OverviewRange {
    let subject = &report.subject;
    let start = subject.since.unwrap_or(subject.at) - USAGE_BEFORE_MS;
    OverviewRange::ALL
        .into_iter()
        .find(|range| subject.at - start <= range.bucket_ms() * range.bucket_count() as i64)
        .unwrap_or(OverviewRange::Week)
}

/// The readings with what Prometheus answered; `None` until it does.
fn with_past(
    report: &IncidentUi,
    readings: &Readings,
    data: &HostData,
    usage: &UsageSnapshot,
) -> Option<Readings> {
    let asked = readings.asked.as_ref()?;
    let answer = data
        .usage_history
        .as_ref()
        .filter(|answer| answer.key == asked.key && answer.range == asked.range)?;
    if answer.read.is_none() && answer.failed.is_none() {
        return None;
    }
    let mut next = readings.clone();
    next.asked = None;
    next.failed = answer.failed.clone();
    if let Some(history) = &answer.read {
        let live = usage.pods.get(&readings.pod);
        let live = live.map_or(&[][..], |held| &held.points);
        let from = report.subject.at - asked.range.bucket_ms() * asked.range.bucket_count() as i64;
        next.points = Series::joined(Some(history), from, history.step, live, usage).points;
        keep_around(report, &mut next.points);
    }
    Some(next)
}

/// Keeps the points from a little before the problem to its end.
fn keep_around(report: &IncidentUi, points: &mut Vec<HistoryPoint>) {
    let from = report.subject.since.map(|since| since - USAGE_BEFORE_MS);
    let to = match report.subject.ended {
        Some(ended) => ended + USAGE_AFTER_MS,
        None => report.end(),
    };
    points.retain(|point| from.is_none_or(|from| point.at >= from) && point.at <= to);
}

// ---------------------------------------------------------------- the text

/// A part, as the dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// Which one.
    pub id: &'static str,
    /// Its name.
    pub name: String,
    /// It is in the text.
    pub on: bool,
    /// The small line under its name.
    pub line: String,
    /// What it should say could not be had.
    pub missing: bool,
}

/// The report as it is now: its text, and its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The text, exactly as it is copied and saved.
    pub written: Written,
    /// Every part, in order, the ones that were taken out too.
    pub parts: Vec<Shown>,
}

/// Writes the report, in the language it opened in and in the time zone of `catalog`.
pub fn write(catalog: &Catalog, report: &IncidentUi) -> Page {
    let catalog = &catalog.clone().with_locale(report.subject.language);
    let sheet = parts::Sheet { catalog, report };
    let mut sections = Vec::new();
    let mut shown = Vec::new();
    for part in parts::PARTS {
        let on = !report.without.contains(part.id);
        let says = (part.write)(&sheet);
        let name = catalog.text(part.name);
        if on {
            sections.push(Section {
                title: part.titled.then(|| name.clone()),
                blocks: says.blocks,
            });
        }
        shown.push(Shown {
            id: part.id,
            name,
            on,
            line: says.line,
            missing: says.missing,
        });
    }
    let subject = &report.subject;
    let server = subject.server.as_deref();
    let written = catalog.write_incident(
        &Report {
            title: subject.title.clone(),
            notes: report.notes.clone(),
            sections,
            length: report.length,
            at: subject.at,
        },
        &|text| hide(text, server),
    );
    Page {
        written,
        parts: shown,
    }
}

/// `text` without what looks like a secret, nor the address of the server of the context.
fn hide(text: &str, server: Option<&str>) -> (String, u32) {
    let mut text = text.to_string();
    let mut count = 0;
    for address in server.map(addresses).unwrap_or_default() {
        let found;
        (text, found) = hide_address(&text, address);
        count += found;
    }
    let hidden = kd_shell::incident::hide(&text);
    (hidden.text, count + hidden.count)
}

/// `text` without `address`, and how many times it was there. Inside a longer name it is not the
/// one of the server: `10.0.0.1` in `10.0.0.15`.
fn hide_address(text: &str, address: &str) -> (String, u32) {
    let (mut kept, mut count) = (String::with_capacity(text.len()), 0);
    // What is written in `kept` already, and where to look for the next one.
    let (mut written, mut from) = (0, 0);
    while let Some(found) = text[from..].find(address) {
        let (start, end) = (from + found, from + found + address.len());
        if ends_in_a_name(&text[..start]) || text[end..].starts_with(char::is_alphanumeric) {
            // The next one can start inside this one.
            from = start + text[start..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        kept.push_str(&text[written..start]);
        kept.push_str("[REDACTED]");
        count += 1;
        (written, from) = (end, end);
    }
    kept.push_str(&text[written..]);
    (kept, count)
}

/// Whether `before` ends with a letter or a digit of a name, and not of an escape: `\n`,
/// `\u003c`, `%2F`, an ANSI colour.
fn ends_in_a_name(before: &str) -> bool {
    let mark = before.trim_end_matches(char::is_alphanumeric);
    let word = &before[mark.len()..];
    let hex = |digits: &str, count| {
        digits.len() == count && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
    };
    let escape = match mark.chars().next_back() {
        Some('\\') => {
            word.chars().count() == 1
                || word.strip_prefix('u').is_some_and(|code| hex(code, 4))
                || word.strip_prefix('x').is_some_and(|code| hex(code, 2))
        }
        // `%252F`: encoded twice.
        Some('%') => hex(word.trim_start_matches("25"), 2) || word == "25",
        Some('[' | ';') => word
            .strip_suffix('m')
            .is_some_and(|colour| colour.bytes().all(|digit| digit.is_ascii_digit())),
        _ => false,
    };
    !word.is_empty() && !escape
}

/// What names the server in a text: its host with its port, then its host alone, unless it
/// is this computer (`127.0.0.1` in a log is about the container).
fn addresses(server: &str) -> Vec<&str> {
    let host = server.rsplit_once(':').map_or(server, |(host, _)| host);
    let bare = host.trim_matches(['[', ']']);
    let here = bare == "localhost"
        || bare
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback() || address.is_unspecified());
    let mut names = vec![server];
    if !here && host != server {
        names.push(host);
    }
    names.retain(|name| name.len() >= 4);
    names
}

/// The start of the name of the file: the report, what it is about, when.
pub fn file_base(catalog: &Catalog, report: &IncidentUi) -> String {
    let stamp = catalog.file_stamp(report.subject.at);
    let mut name = crate::logs::file_safe(&report.subject.cause.key.name);
    name.truncate(120);
    format!("incident-{name}-{stamp}")
}

#[cfg(test)]
mod tests;
