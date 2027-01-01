//! The host side of the page of the rules of Kyverno and of Gatekeeper
//! ([`kd_api::compliance`], X11 to X20): when the rules and the reports are read, and what the
//! page is told. Private: it uses kd-core.
//!
//! The live host owns one [`ComplianceHost`] on its engine thread. Nothing is read until the
//! page opens, nor when the cluster has none of the tools:
//! - opening the page reads the rules, and beside them the lists of the reports: the rules show
//!   first, then who breaks them. What was read answers for a few minutes; other namespaces are
//!   taken from what was read for every namespace when it was;
//! - the reports wait for the Pods: without them nothing says which are about what runs;
//! - then whole reports are read by themselves: [`BROKEN`] of those with broken rules, the worst
//!   first, and [`CLEAN`] of the others, which say the rules that were checked. The next ones
//!   wait for a click;
//! - after a change made in the app, the rules are read again, not the reports: the engines
//!   take minutes to write them;
//! - closing the page stops what is being read for it.

use std::collections::VecDeque;

use kd_api::compliance::{
    ComplianceGap, ComplianceRead, ComplianceReport, ComplianceTools, PolicyTool,
};
use kd_api::upgrade::GapWhy;
use kd_api::{Command, Event, EventMessage, Generation, ObjectKey, UnixMillis};
use kd_core::compliance::{ComplianceBoard, Definitions, Listed, PolicyKinds};
use kd_core::scans::{Board, Lists, ReportKinds, ReportRef, RuleReport, Wholes};

use crate::detail::EventSink;
use crate::scans::{Sees, cut_of, is_old};

/// The reports with broken rules read by themselves, and at each click; those of the policies
/// and those of the checks of Trivy count apart.
pub(crate) const BROKEN: usize = 100;

/// The same for the reports where every rule is respected.
pub(crate) const CLEAN: usize = 40;

/// The whole reports of one task: the page is told after each.
const GROUP: usize = 20;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ComplianceTask {
    /// Read the rules; answer a [`ComplianceInput::Rules`].
    Rules {
        /// Number of the reading.
        id: u64,
        /// The kinds of rules the cluster serves.
        kinds: PolicyKinds,
        /// The namespaces; empty: all of them.
        namespaces: Vec<String>,
    },
    /// List the reports; answer a [`ComplianceInput::Reports`].
    Reports {
        /// Number of the reading.
        id: u64,
        /// The kinds of reports about rules the cluster serves.
        kinds: ReportKinds,
        /// The namespaces; empty: all of them.
        namespaces: Vec<String>,
    },
    /// Read these whole reports; answer a [`ComplianceInput::Wholes`].
    Wholes {
        /// Number of the reading.
        id: u64,
        /// The reports.
        reports: Vec<ReportRef>,
    },
    /// Forget what is being read.
    Cancel,
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) enum ComplianceInput {
    /// The rules, and what is missing of them.
    Rules {
        /// Number of the reading.
        id: u64,
        /// The rules, their exceptions and their engines.
        found: Box<Definitions>,
        /// What could not be read.
        gaps: Vec<ComplianceGap>,
    },
    /// The lists of the reports, and what is missing of them.
    Reports {
        /// Number of the reading.
        id: u64,
        /// The reports, by their columns.
        lists: Box<Lists>,
        /// What could not be listed.
        gaps: Vec<ComplianceGap>,
    },
    /// Whole reports.
    Wholes {
        /// Number of the reading.
        id: u64,
        /// Each report asked for.
        reports: Vec<(ReportRef, Result<RuleReport, GapWhy>)>,
    },
}

/// Whether [`ComplianceHost::handle`] takes `command`.
pub(crate) fn is_compliance_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AskCompliance { .. }
            | Command::RefreshCompliance
            | Command::ReadMoreCompliance
            | Command::LeaveCompliance
    )
}

/// What was read of one side: the rules, or the lists of the reports.
#[derive(Debug)]
struct Side<T> {
    /// It must be read as soon as it can.
    due: bool,
    reading: Option<u64>,
    kept: Option<Kept<T>>,
}

#[derive(Debug)]
struct Kept<T> {
    at: UnixMillis,
    /// The namespaces it is of; empty: all of them.
    namespaces: Vec<String>,
    read: Box<T>,
    gaps: Vec<ComplianceGap>,
    /// The network cut it.
    cut: bool,
}

impl<T> Default for Side<T> {
    fn default() -> Self {
        Side {
            due: false,
            reading: None,
            kept: None,
        }
    }
}

impl<T> Side<T> {
    /// Whether what was read answers for `namespaces`. What was read for every namespace has
    /// each, unless a part was refused.
    fn answers(&self, namespaces: &[String]) -> bool {
        self.kept.as_ref().is_some_and(|kept| {
            kept.namespaces == *namespaces || (kept.namespaces.is_empty() && kept.gaps.is_empty())
        })
    }

    fn is_old(&self, now: UnixMillis) -> bool {
        self.kept.as_ref().is_none_or(|kept| is_old(kept.at, now))
    }

    /// Whether a reading is due over what is on screen.
    fn holds(&self) -> bool {
        self.due && self.kept.is_some()
    }

    /// Whether it is being read. What was read stays while the host is not `connected`.
    fn is_read(&self, connected: bool) -> bool {
        self.reading.is_some() || (self.due && (connected || self.kept.is_none()))
    }

    /// Reads it again, unless it is being read.
    fn again(&mut self) {
        self.due |= self.reading.is_none();
    }

    fn stop(&mut self) -> bool {
        self.due = false;
        self.reading.take().is_some()
    }

    /// The session ended: what is in flight never answers.
    fn lost(&mut self) -> bool {
        let lost = self.reading.take().is_some();
        self.due |= lost;
        lost
    }

    /// Keeps what the reading `id` found; false when nobody waits for it.
    fn take(
        &mut self,
        id: u64,
        read: Box<T>,
        gaps: Vec<ComplianceGap>,
        namespaces: Vec<String>,
        at: UnixMillis,
    ) -> bool {
        if self.reading != Some(id) {
            return false;
        }
        self.reading = None;
        self.kept = Some(Kept {
            at,
            namespaces,
            read,
            gaps,
            cut: false,
        });
        true
    }

    /// The network cut its reading: what was read before stays, and it is to be read again.
    fn keep(&mut self) {
        self.reading = None;
        self.due = true;
    }

    /// The same, for what was read of a first reading.
    fn note_cut(&mut self) {
        if let Some(kept) = &mut self.kept {
            kept.cut = true;
        }
        self.due = true;
    }

    /// The page closes: what was cut answers nothing when it opens again.
    fn forget_cut(&mut self) {
        self.kept.take_if(|kept| kept.cut);
    }
}

/// The page, and what answers it.
#[derive(Debug, Default)]
pub(crate) struct ComplianceHost {
    last_id: u64,
    /// The namespaces of the page, while it is open; empty: all of them.
    asked: Option<Vec<String>>,
    rules: Side<Definitions>,
    reports: Side<Lists>,
    /// The kinds the rules were read of: they give an object its key.
    kinds: PolicyKinds,
    /// The kinds of the reports read, and when the cluster said the kinds seen last.
    report_kinds: ReportKinds,
    kinds_at: Option<UnixMillis>,
    wholes: Wholes,
    board: Option<Board>,
    /// The board was made when the Pods were known.
    with_pods: bool,
    /// The board must be made again.
    place: bool,
    /// The whole reports to read, and those being read.
    queue: VecDeque<ReportRef>,
    reading_wholes: Option<(u64, Vec<ReportRef>)>,
    /// Those the network cut: they are to be read again.
    cut_wholes: Vec<ReportRef>,
    /// The page must be told again.
    changed: bool,
    outbox: Option<Box<ComplianceReport>>,
}

crate::host::forgets!(ComplianceHost);

impl ComplianceHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        ComplianceHost::default()
    }

    /// Whether the page is open: otherwise there is nothing to do at a tick.
    pub(crate) fn is_open(&self) -> bool {
        self.asked.is_some()
    }

    /// The uid of a rule or of an exception, as it was read last.
    pub(crate) fn uid_of(&self, object: &ObjectKey) -> Option<String> {
        self.rules.kept.as_ref()?.read.uid_of(&self.kinds, object)
    }

    /// The namespace an engine runs in, when the page found it.
    pub(crate) fn engine_namespace(&self, tool: PolicyTool) -> Option<&str> {
        self.rules.kept.as_ref()?.read.engine_namespace(tool)
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        now: UnixMillis,
    ) -> Option<ComplianceTask> {
        match command {
            Command::AskCompliance { namespaces } if !stale => return self.ask(namespaces, now),
            Command::RefreshCompliance if !stale && self.is_open() => {
                self.rules.again();
                self.reports.again();
                self.changed = true;
            }
            Command::ReadMoreCompliance if !stale && self.is_open() => self.read_more(),
            Command::LeaveCompliance => {
                self.asked = None;
                self.outbox = None;
                self.changed = false;
                self.board = None;
                self.rules.forget_cut();
                self.reports.forget_cut();
                return self.stop();
            }
            _ => {}
        }
        None
    }

    fn ask(&mut self, namespaces: &[String], now: UnixMillis) -> Option<ComplianceTask> {
        let opens = self.asked.is_none();
        let same = self.asked.as_deref() == Some(namespaces);
        self.asked = Some(namespaces.to_vec());
        self.changed = true;
        if same {
            return None;
        }
        // What is being read is of the namespaces before.
        let task = self.stop();
        self.board = None;
        self.place = true;
        self.rules.due = !self.rules.answers(namespaces) || (opens && self.rules.is_old(now));
        self.reports.due = !self.reports.answers(namespaces) || (opens && self.reports.is_old(now));
        // What is of other namespaces is not shown while the right ones are read.
        if !self.rules.answers(namespaces) {
            self.rules.kept = None;
        }
        if !self.reports.answers(namespaces) {
            self.reports.kept = None;
        }
        task
    }

    /// A change was made in the app: the rules are not what was read any more.
    pub(crate) fn acted(&mut self) {
        if self.is_open() {
            // The one that runs may have read the rule before its change.
            self.rules.due = true;
            self.changed = true;
        } else {
            self.rules.kept = None;
        }
    }

    /// Reads the next whole reports.
    fn read_more(&mut self) {
        let Some(board) = &self.board else { return };
        let next = [
            board.rules_to_read(&self.wholes, BROKEN),
            board.clean_to_read(&self.wholes, CLEAN),
        ];
        self.enqueue(next.concat());
    }

    /// Adds `more` to what is read, each report once.
    fn enqueue(&mut self, more: Vec<ReportRef>) {
        for at in more {
            let runs = self
                .reading_wholes
                .as_ref()
                .is_some_and(|(_, reports)| reports.contains(&at));
            if !runs && !self.queue.contains(&at) {
                self.queue.push_back(at);
            }
        }
        self.changed = true;
    }

    /// Forgets what is being read.
    fn stop(&mut self) -> Option<ComplianceTask> {
        self.place = false;
        self.queue.clear();
        self.forget_cut();
        let rules = self.rules.stop();
        let reports = self.reports.stop();
        let wholes = self.reading_wholes.take().is_some();
        (rules || reports || wholes).then_some(ComplianceTask::Cancel)
    }

    /// Nothing says any more why the reports that the network cut are not there.
    fn forget_cut(&mut self) -> Vec<ReportRef> {
        for at in &self.cut_wholes {
            self.wholes.rules.remove(at);
        }
        std::mem::take(&mut self.cut_wholes)
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// Whether a reading is due over what is on screen.
    pub(crate) fn holds(&self) -> bool {
        self.rules.holds() || self.reports.holds() || !self.cut_wholes.is_empty()
    }

    /// The readings to start now, when some are due and the host is `connected`. Then works out
    /// what the page must be told.
    pub(crate) fn tick(
        &mut self,
        connected: bool,
        sees: Sees<'_>,
        now: UnixMillis,
    ) -> Vec<ComplianceTask> {
        let mut tasks = Vec::new();
        let Some(asked) = self.asked.clone() else {
            return tasks;
        };
        if connected && !self.cut_wholes.is_empty() {
            let again = self.forget_cut();
            self.enqueue(again);
        }
        let known = connected && sees.knows_kinds();
        let ready = known && sees.settled();
        let served = sees.kinds.kinds();
        // A tool that was installed, or the first rule of a new kind.
        if known && self.kinds_at != served.discovered_at {
            self.kinds_at = served.discovered_at;
            self.rules.due |= self.kinds != PolicyKinds::of(served);
            self.reports.due |= self.report_kinds != ReportKinds::of(served).about_rules();
            self.changed = true;
        }
        if self.rules.due && known && self.rules.reading.is_none() {
            self.rules.due = false;
            self.changed = true;
            self.kinds = PolicyKinds::of(served);
            if !self.kinds.is_empty() {
                let id = self.next_id();
                self.rules.reading = Some(id);
                tasks.push(ComplianceTask::Rules {
                    id,
                    kinds: self.kinds.clone(),
                    namespaces: asked.clone(),
                });
            }
        }
        if self.reports.due && ready && self.reports.reading.is_none() {
            self.reports.due = false;
            self.changed = true;
            self.report_kinds = ReportKinds::of(served).about_rules();
            if self.report_kinds.tools().any() {
                let id = self.next_id();
                self.reports.reading = Some(id);
                tasks.push(ComplianceTask::Reports {
                    id,
                    kinds: self.report_kinds.clone(),
                    namespaces: asked.clone(),
                });
            }
        }
        // The Pods came after the board: what does not run is known now.
        self.place |= sees.holds_pods && !self.with_pods && self.board.is_some();
        if self.place {
            self.place = false;
            self.with_pods = sees.holds_pods;
            self.queue.clear();
            let none = Lists::default();
            let lists = self.reports.kept.as_ref().map_or(&none, |kept| &*kept.read);
            self.board = Some(Board::new(lists, sees.state, sees.kinds.kinds(), &asked));
            self.read_more();
        }
        if ready && self.reading_wholes.is_none() && !self.queue.is_empty() {
            let group = self.queue.len().min(GROUP);
            let reports: Vec<ReportRef> = self.queue.drain(..group).collect();
            let id = self.next_id();
            self.reading_wholes = Some((id, reports.clone()));
            self.changed = true;
            tasks.push(ComplianceTask::Wholes { id, reports });
        }
        if std::mem::take(&mut self.changed) {
            self.outbox = Some(Box::new(self.report(sees, &asked, connected, now)));
        }
        tasks
    }

    /// Takes what the I/O side read; what nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: ComplianceInput, now: UnixMillis) {
        let namespaces = self.asked.clone().unwrap_or_default();
        match input {
            ComplianceInput::Rules { id, found, gaps } => {
                self.changed |= self.rules.take(id, found, gaps, namespaces, now);
            }
            ComplianceInput::Reports { id, lists, gaps } => {
                if self.reports.reading != Some(id) {
                    return;
                }
                match &self.reports.kept {
                    Some(kept) => self.wholes.keep_unchanged(&kept.read, &lists),
                    None => self.wholes = Wholes::default(),
                }
                self.reports.take(id, lists, gaps, namespaces, now);
                self.place = true;
                self.changed = true;
            }
            ComplianceInput::Wholes { id, reports } => {
                if self.reading_wholes.take_if(|(own, _)| *own == id).is_none() {
                    return;
                }
                self.wholes.rules.extend(reports);
                self.changed = true;
            }
        }
    }

    /// Takes a reading that the network cut: it says nothing of the cluster. What was read
    /// before stays, and the page is to be read again. Returns whether it was waited for.
    pub(crate) fn cut(&mut self, input: ComplianceInput, now: UnixMillis) -> bool {
        match &input {
            ComplianceInput::Rules { id, .. } => {
                if self.rules.reading != Some(*id) {
                    return false;
                }
                if self.rules.kept.is_some() {
                    self.rules.keep();
                } else {
                    self.apply(input, now);
                    self.rules.note_cut();
                }
            }
            ComplianceInput::Reports { id, .. } => {
                if self.reports.reading != Some(*id) {
                    return false;
                }
                if self.reports.kept.is_some() {
                    self.reports.keep();
                } else {
                    self.apply(input, now);
                    self.reports.note_cut();
                }
            }
            ComplianceInput::Wholes { id, reports } => {
                if (self.reading_wholes.as_ref()).is_none_or(|(own, _)| own != id) {
                    return false;
                }
                let cut: Vec<ReportRef> = cut_of(reports).collect();
                self.apply(input, now);
                self.cut_wholes.extend(cut);
            }
        }
        self.changed = true;
        true
    }

    /// The session ended: what is in flight never answers. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        self.changed |= self.rules.lost();
        self.changed |= self.reports.lost();
        if let Some((_, reports)) = self.reading_wholes.take() {
            for at in reports.into_iter().rev() {
                self.queue.push_front(at);
            }
            self.changed = true;
        }
    }

    fn report(
        &self,
        sees: Sees<'_>,
        asked: &[String],
        connected: bool,
        now: UnixMillis,
    ) -> ComplianceReport {
        let kinds = sees.kinds.kinds();
        let waits = !connected && self.holds();
        let reading_whole = self.reading_wholes.is_some() || (!self.queue.is_empty() && !waits);
        let tools = ComplianceTools::of(kinds);
        // Before the rules are there, what the reports name is not the rule of another tool.
        let known = self.rules.kept.is_some() || !tools.manages();
        let none = Definitions::default();
        let mut report = match self.board.as_ref().filter(|_| known) {
            Some(board) => ComplianceBoard {
                definitions: self.rules.kept.as_ref().map_or(&none, |kept| &*kept.read),
                reports: board,
                wholes: &self.wholes,
                listed: self.listed(tools),
                kinds,
                namespaces: asked,
                reading_whole,
                now,
            }
            .answer(),
            None => ComplianceReport::default(),
        };
        report.tools = tools;
        report.tools_unknown = kinds.failure.is_some() && kinds.discovered_at.is_none();
        report.reading = self.rules.is_read(connected) || self.reports.is_read(connected);
        report.reading_whole = reading_whole;
        let rules = self.rules.kept.as_ref().map(|kept| (kept.at, &kept.gaps));
        let reports = self.reports.kept.as_ref().map(|kept| (kept.at, &kept.gaps));
        // The oldest of the two: nothing on the page is older.
        report.read_at = rules
            .into_iter()
            .chain(reports)
            .map(|(at, _)| at)
            .min()
            .filter(|_| known);
        report.gaps = rules
            .into_iter()
            .chain(reports)
            .flat_map(|(_, gaps)| gaps)
            .cloned()
            .collect();
        let answered = (self.rules.kept.as_ref()).is_some_and(|kept| kept.read.answered)
            || (self.reports.kept.as_ref()).is_some_and(|kept| kept.read.answered);
        report.nothing_read = !answered && !report.gaps.is_empty();
        report
    }

    /// What became of the lists of the reports of the engines.
    fn listed(&self, tools: ComplianceTools) -> Listed {
        if !tools.reports {
            return Listed::NotServed;
        }
        match &self.reports.kept {
            None => Listed::Reading,
            Some(kept) => kept
                .gaps
                .iter()
                .find(|gap| gap.read == ComplianceRead::Reports)
                .map_or(Listed::Yes, |gap| Listed::Unread(gap.why)),
        }
    }

    /// Sends what waits to `sink`, tagged with `generation`, when it has room. Returns
    /// whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let Some(report) = self.outbox.take() else {
            return false;
        };
        let body = Event::ComplianceUpdated { report };
        match sink.try_send(EventMessage { generation, body }) {
            Some(EventMessage {
                body: Event::ComplianceUpdated { report },
                ..
            }) => {
                self.outbox = Some(report);
                false
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests;
