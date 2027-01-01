//! The host side of what the scanners and the policy engines wrote ([`kd_api::scans`], X1 to
//! X10): when the reports are read, and what the page and the tab are told. Private: it uses
//! kd-core.
//!
//! The live host owns one [`ScansHost`] on its engine thread. Nothing is read until the page or
//! the tab opens, nor when the cluster has none of the tools:
//! - opening the page lists the reports, by their columns. What was read answers for
//!   [`FRESH_MS`]; other namespaces are taken from the lists of every namespace when there are;
//! - the lists wait for the Pods: without them nothing says which reports are about what runs,
//!   and the whole reports of old revisions would be read;
//! - then the whole reports of the worst are read by itself: [`IMAGES`]. The next ones wait for
//!   a click;
//! - reading again keeps the whole reports that did not change since;
//! - closing the page stops what is being read for it. The tab has a reading of its own.

use std::collections::VecDeque;

use kd_api::scans::{ImageFixes, ScanGap, ScanTools, ScansReport, WorkloadScans};
use kd_api::time::{DurationMillis, is_due};
use kd_api::upgrade::GapWhy;
use kd_api::{Command, Event, EventMessage, Freshness, Generation, Kind, ObjectKey, UnixMillis};
use kd_core::model::{FirstList, State};
use kd_core::scans::{Board, Lists, ReportKinds, ReportRef, Subject, Wholes};

use crate::detail::EventSink;
use crate::kinds::KindHost;

/// How long what was read answers.
pub(crate) const FRESH_MS: DurationMillis = 5 * 60_000;

/// The images whose whole report is read by itself, and at each click.
pub(crate) const IMAGES: usize = 20;

/// The whole reports of one task: the page is told after each.
const GROUP: usize = 20;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScansTask {
    /// List the reports; answer a [`ScansInput::Lists`].
    Lists {
        /// Number of the reading.
        id: u64,
        /// The kinds of reports the cluster serves.
        kinds: ReportKinds,
        /// The namespaces; empty: all of them.
        namespaces: Vec<String>,
    },
    /// Read these whole reports, beside what is being read; answer a [`ScansInput::Wholes`].
    Wholes {
        /// Number of the reading.
        id: u64,
        /// The reports.
        reports: Vec<ReportRef>,
    },
    /// Read what is about a workload; answer a [`ScansInput::Workload`].
    Workload {
        /// Number of the reading.
        id: u64,
        /// The kinds of reports the cluster serves.
        kinds: ReportKinds,
        /// The workload.
        subject: Box<Subject>,
    },
    /// Forget what is being read for the page.
    Cancel,
    /// Forget what is being read for the tab.
    CancelWorkload,
}

/// The whole report of an image, or why it was not read.
pub(crate) type Whole = Result<ImageFixes, GapWhy>;

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) enum ScansInput {
    /// The lists, and what is missing of them.
    Lists {
        /// Number of the reading.
        id: u64,
        /// The reports.
        lists: Box<Lists>,
        /// What could not be listed.
        gaps: Vec<ScanGap>,
    },
    /// Whole reports.
    Wholes {
        /// Number of the reading.
        id: u64,
        /// Each report asked for.
        reports: Vec<(ReportRef, Whole)>,
    },
    /// What is about a workload.
    Workload {
        /// Number of the reading.
        id: u64,
        /// What its tab shows.
        scans: Box<WorkloadScans>,
    },
}

/// Whether [`ScansHost::handle`] takes `command`.
pub(crate) fn is_scans_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AskScans { .. }
            | Command::RefreshScans
            | Command::ReadMoreScans
            | Command::OpenScan { .. }
            | Command::LeaveScans
            | Command::AskWorkloadScans { .. }
            | Command::RefreshWorkloadScans
    )
}

/// What the reports are brought to.
#[derive(Clone, Copy)]
pub(crate) struct Sees<'a> {
    /// The Pods the app follows.
    pub(crate) state: &'a State,
    /// Whether they were listed.
    pub(crate) holds_pods: bool,
    /// What the cluster serves.
    pub(crate) kinds: &'a KindHost,
}

impl Sees<'_> {
    /// Whether the cluster said what it serves, or that it will not.
    pub(crate) fn knows_kinds(&self) -> bool {
        let kinds = self.kinds.kinds();
        kinds.discovered_at.is_some() || kinds.failure.is_some()
    }

    /// Whether the Pods are there, or will not come.
    pub(crate) fn settled(&self) -> bool {
        self.holds_pods
            || self.state.first_list(Kind::Pod, None) == Some(FirstList::Failed)
            || self.state.freshness.iter().any(|(scope, freshness)| {
                scope.kind == Kind::Pod && matches!(freshness, Freshness::Forbidden { .. })
            })
    }
}

/// The lists as they were read.
#[derive(Debug)]
struct Kept {
    at: UnixMillis,
    /// The namespaces they are of; empty: all of them.
    namespaces: Vec<String>,
    lists: Box<Lists>,
    gaps: Vec<ScanGap>,
    /// The network cut them.
    cut: bool,
}

/// The workload of the open tab.
#[derive(Debug)]
struct Open {
    key: ObjectKey,
    /// It must be read.
    due: bool,
    reading: Option<u64>,
    scans: Option<Box<WorkloadScans>>,
}

/// The page, the tab, and what answers them.
#[derive(Debug, Default)]
pub(crate) struct ScansHost {
    last_id: u64,
    /// The namespaces of the page, while it is open; empty: all of them.
    asked: Option<Vec<String>>,
    kept: Option<Kept>,
    wholes: Wholes,
    board: Option<Board>,
    /// The board was made when the Pods were known.
    with_pods: bool,
    /// The lists must be read as soon as they can.
    due: bool,
    reading: Option<u64>,
    /// The kinds of the reports read, and when the cluster said the kinds seen last.
    kinds: ReportKinds,
    kinds_at: Option<UnixMillis>,
    /// The board must be made again, then the first whole reports read.
    place: bool,
    /// The whole reports to read, and those being read.
    queue: VecDeque<ReportRef>,
    reading_wholes: Option<(u64, Vec<ReportRef>)>,
    /// Those the network cut: they are to be read again.
    cut_wholes: Vec<ReportRef>,
    /// The image unfolded, whose report is not read yet, and its reading.
    unfolded: Option<String>,
    opening: Option<(u64, ReportRef)>,
    open: Option<Open>,
    /// The page, or the tab, must be told again.
    changed: bool,
    tab_changed: bool,
    outbox: Option<Box<ScansReport>>,
    tab_outbox: Option<Box<WorkloadScans>>,
}

crate::host::forgets!(ScansHost);

impl ScansHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        ScansHost::default()
    }

    /// Whether the page or the tab is open: otherwise there is nothing to do at a tick.
    pub(crate) fn is_open(&self) -> bool {
        self.asked.is_some() || self.open.is_some()
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        now: UnixMillis,
    ) -> Option<ScansTask> {
        match command {
            Command::AskScans { namespaces } if !stale => {
                return self.ask(namespaces, now);
            }
            Command::RefreshScans if !stale && self.asked.is_some() => {
                self.due |= self.reading.is_none();
                self.changed = true;
            }
            Command::ReadMoreScans if !stale => {
                if let Some(board) = self.board.as_ref().filter(|_| self.asked.is_some()) {
                    let more = board.images_to_read(&self.wholes, IMAGES);
                    self.enqueue(more);
                }
            }
            Command::OpenScan { image } if !stale && self.asked.is_some() => {
                self.unfolded = Some(image.clone());
            }
            Command::LeaveScans => return self.leave(),
            Command::AskWorkloadScans { key: None } => return self.leave_tab(),
            Command::AskWorkloadScans { key: Some(key) } if !stale => {
                self.tab_changed = true;
                let known = self.open.as_ref().filter(|open| open.key == *key);
                let fresh = known.is_some_and(|open| {
                    open.reading.is_some()
                        || open
                            .scans
                            .as_ref()
                            .and_then(|scans| scans.read_at)
                            .is_some_and(|at| !is_old(at, now))
                });
                if !fresh {
                    let task = self.leave_tab();
                    self.tab_changed = true;
                    self.open = Some(Open {
                        key: key.clone(),
                        due: true,
                        reading: None,
                        scans: None,
                    });
                    return task;
                }
            }
            Command::RefreshWorkloadScans if !stale => {
                if let Some(open) = &mut self.open {
                    open.due |= open.reading.is_none();
                    self.tab_changed = true;
                }
            }
            _ => {}
        }
        None
    }

    fn ask(&mut self, namespaces: &[String], now: UnixMillis) -> Option<ScansTask> {
        let opens = self.asked.is_none();
        let same = self.asked.as_deref() == Some(namespaces);
        self.asked = Some(namespaces.to_vec());
        self.changed = true;
        if same {
            return None;
        }
        let kept = self.kept.as_ref().filter(|_| self.covers(namespaces));
        let answers = kept.is_some_and(|kept| !kept.cut && !(opens && is_old(kept.at, now)));
        // What is being read is of the namespaces before.
        let task = self.stop();
        self.board = None;
        if answers {
            self.place = true;
        } else {
            self.due = true;
        }
        task
    }

    /// Whether the lists that were read answer for `namespaces`. Those of every namespace have
    /// those of each, unless one was refused.
    fn covers(&self, namespaces: &[String]) -> bool {
        self.kept.as_ref().is_some_and(|kept| {
            kept.namespaces == *namespaces || (kept.namespaces.is_empty() && kept.gaps.is_empty())
        })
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

    /// Forgets what is being read for the page.
    fn stop(&mut self) -> Option<ScansTask> {
        self.due = false;
        self.place = false;
        self.queue.clear();
        self.forget_cut();
        self.unfolded = None;
        let lists = self.reading.take().is_some();
        let wholes = self.reading_wholes.take().is_some();
        let opening = self.opening.take().is_some();
        (lists || wholes || opening).then_some(ScansTask::Cancel)
    }

    /// Nothing says any more why the reports that the network cut are not there.
    fn forget_cut(&mut self) -> Vec<ReportRef> {
        for at in &self.cut_wholes {
            self.wholes.images.remove(at);
        }
        std::mem::take(&mut self.cut_wholes)
    }

    fn leave(&mut self) -> Option<ScansTask> {
        self.asked = None;
        self.outbox = None;
        self.changed = false;
        self.board = None;
        // They answer nothing: the page reads again when it opens.
        self.kept.take_if(|kept| kept.cut);
        self.stop()
    }

    fn leave_tab(&mut self) -> Option<ScansTask> {
        self.tab_changed = false;
        self.tab_outbox = None;
        let open = self.open.take()?;
        open.reading.map(|_| ScansTask::CancelWorkload)
    }

    /// Whether a reading is due over what the page, or the tab, has on screen.
    pub(crate) fn holds(&self) -> bool {
        self.page_holds() || self.tab_holds() || !self.cut_wholes.is_empty()
    }

    fn page_holds(&self) -> bool {
        let asked = self.asked.as_ref().filter(|_| self.due);
        asked.is_some_and(|asked| self.covers(asked))
    }

    fn tab_holds(&self) -> bool {
        let open = self.open.as_ref().filter(|open| open.due);
        open.is_some_and(|open| open.scans.is_some())
    }

    /// The readings to start now, when some are due and the host is `connected`. Then works out
    /// what the page and the tab must be told.
    pub(crate) fn tick(
        &mut self,
        connected: bool,
        sees: Sees<'_>,
        now: UnixMillis,
    ) -> Vec<ScansTask> {
        let mut tasks = Vec::new();
        if connected && !self.cut_wholes.is_empty() {
            let again = self.forget_cut();
            self.enqueue(again);
        }
        let ready = connected && sees.knows_kinds() && sees.settled();
        let served = sees.kinds.kinds();
        // A tool may have been installed.
        if ready && self.kinds_at != served.discovered_at {
            self.kinds_at = served.discovered_at;
            let kinds = ReportKinds::of(served);
            if kinds != self.kinds {
                self.kinds = kinds;
                if self.asked.is_some() {
                    self.due = true;
                } else {
                    self.kept = None;
                }
                if let Some(open) = &mut self.open {
                    open.due = true;
                }
            }
            self.changed = true;
            self.tab_changed = true;
        }
        if self.asked.is_some() {
            // What was read stays, with its time, until it can be read again.
            let waits = !connected && self.page_holds();
            self.place |= waits && self.board.is_none();
            self.tick_page(ready, sees, &mut tasks);
            if std::mem::take(&mut self.changed) {
                self.outbox = Some(Box::new(self.report(sees, waits, now)));
            }
        }
        if self.open.is_some() {
            tasks.extend(self.tick_tab(ready, sees));
            if std::mem::take(&mut self.tab_changed) {
                let waits = !connected && self.tab_holds();
                self.tab_outbox = self.tab(sees, waits).map(Box::new);
            }
        }
        tasks
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn tick_page(&mut self, ready: bool, sees: Sees<'_>, tasks: &mut Vec<ScansTask>) {
        if self.due && ready && self.reading.is_none() {
            self.due = false;
            self.changed = true;
            // The page "Compliance" reads the ones about rules.
            let kinds = ReportKinds::of(sees.kinds.kinds()).about_images();
            if kinds.tools().images {
                let id = self.next_id();
                self.reading = Some(id);
                tasks.push(ScansTask::Lists {
                    id,
                    kinds,
                    namespaces: self.asked.clone().unwrap_or_default(),
                });
            }
        }
        // The Pods came after the board: what does not run is known now.
        self.place |= self.board.is_some() && sees.holds_pods && !self.with_pods;
        if let (true, Some(kept), Some(asked)) = (self.place, &self.kept, &self.asked) {
            let board = Board::new(&kept.lists, sees.state, sees.kinds.kinds(), asked);
            self.place = false;
            self.with_pods = sees.holds_pods;
            self.queue.clear();
            let first = board.images_to_read(&self.wholes, IMAGES);
            self.board = Some(board);
            self.enqueue(first);
        }
        if !ready {
            return;
        }
        if self.reading_wholes.is_none() && !self.queue.is_empty() {
            let group = self.queue.len().min(GROUP);
            let reports: Vec<ReportRef> = self.queue.drain(..group).collect();
            let id = self.next_id();
            self.reading_wholes = Some((id, reports.clone()));
            self.changed = true;
            tasks.push(ScansTask::Wholes { id, reports });
        }
        if let Some(board) = &self.board
            && let Some(image) = self.unfolded.take()
            && let Some(at) = board.report_of(&image).cloned()
        {
            let runs = self
                .reading_wholes
                .as_ref()
                .is_some_and(|(_, reports)| reports.contains(&at));
            let read = matches!(self.wholes.images.get(&at), Some(Ok(_)));
            if !runs && !read {
                self.queue.retain(|own| *own != at);
                let id = self.next_id();
                self.opening = Some((id, at.clone()));
                self.changed = true;
                tasks.push(ScansTask::Wholes {
                    id,
                    reports: vec![at],
                });
            }
        }
    }

    fn tick_tab(&mut self, ready: bool, sees: Sees<'_>) -> Option<ScansTask> {
        let open = self.open.as_ref()?;
        if !open.due || !ready || open.reading.is_some() {
            return None;
        }
        let key = open.key.clone();
        let kinds = ReportKinds::of(sees.kinds.kinds());
        let subject = sees
            .kinds
            .kind_of_key(&key)
            .and_then(|kind| Subject::of(sees.state, &key, &kind.name))
            .filter(|_| kinds.tools().any());
        let id = subject.is_some().then(|| self.next_id());
        let open = self.open.as_mut()?;
        open.due = false;
        open.reading = id;
        self.tab_changed = true;
        Some(ScansTask::Workload {
            id: id?,
            kinds,
            subject: Box::new(subject?),
        })
    }

    /// Takes what the I/O side read; what nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: ScansInput, now: UnixMillis) {
        match input {
            ScansInput::Lists { id, lists, gaps } if self.reading == Some(id) => {
                self.reading = None;
                self.changed = true;
                self.place = true;
                match &self.kept {
                    Some(kept) => self.wholes.keep_unchanged(&kept.lists, &lists),
                    None => self.wholes = Wholes::default(),
                }
                self.kept = Some(Kept {
                    at: now,
                    namespaces: self.asked.clone().unwrap_or_default(),
                    lists,
                    gaps,
                    cut: false,
                });
            }
            ScansInput::Wholes { id, reports } => {
                if self
                    .reading_wholes
                    .as_ref()
                    .is_some_and(|(own, _)| *own == id)
                {
                    self.reading_wholes = None;
                } else if self.opening.as_ref().is_some_and(|(own, _)| *own == id) {
                    self.opening = None;
                } else {
                    return;
                }
                self.changed = true;
                self.wholes.images.extend(reports);
            }
            ScansInput::Workload { id, scans } => {
                if let Some(open) = &mut self.open
                    && open.reading == Some(id)
                {
                    open.reading = None;
                    open.scans = Some(scans);
                    self.tab_changed = true;
                }
            }
            ScansInput::Lists { .. } => {}
        }
    }

    /// Takes a reading that the network cut: it says nothing of the cluster. What was read
    /// before stays, and the page is to be read again. Returns whether it was waited for.
    pub(crate) fn cut(&mut self, input: ScansInput, now: UnixMillis) -> bool {
        match &input {
            ScansInput::Lists { id, .. } => {
                if self.reading != Some(*id) {
                    return false;
                }
                if (self.asked.as_ref()).is_some_and(|asked| self.covers(asked)) {
                    self.reading = None;
                    self.changed = true;
                } else {
                    self.apply(input, now);
                    if let Some(kept) = &mut self.kept {
                        kept.cut = true;
                    }
                }
                self.due = true;
            }
            ScansInput::Wholes { id, reports } => {
                let group = self.reading_wholes.as_ref().map(|(own, _)| *own);
                let opening = self.opening.as_ref().map(|(own, _)| *own);
                if ![group, opening].contains(&Some(*id)) {
                    return false;
                }
                let cut: Vec<ReportRef> = cut_of(reports).collect();
                self.apply(input, now);
                self.cut_wholes.extend(cut);
            }
            ScansInput::Workload { id, .. } => {
                let Some(open) = (self.open.as_mut()).filter(|open| open.reading == Some(*id))
                else {
                    return false;
                };
                open.due = true;
                if open.scans.is_some() {
                    open.reading = None;
                    self.tab_changed = true;
                } else {
                    self.apply(input, now);
                }
            }
        }
        true
    }

    /// The session ended: what is in flight never answers. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        if self.reading.take().is_some() {
            self.due = true;
            self.changed = true;
        }
        if let Some((_, reports)) = self.reading_wholes.take() {
            for at in reports.into_iter().rev() {
                self.queue.push_front(at);
            }
            self.changed = true;
        }
        if let Some((_, at)) = self.opening.take() {
            self.queue.push_front(at);
            self.changed = true;
        }
        if let Some(open) = &mut self.open
            && open.reading.take().is_some()
        {
            open.due = true;
            self.tab_changed = true;
        }
    }

    fn report(&self, sees: Sees<'_>, waits: bool, now: UnixMillis) -> ScansReport {
        let kinds = sees.kinds.kinds();
        let mut report = match &self.board {
            Some(board) => board.answer(&self.wholes, kinds, now),
            None => ScansReport::default(),
        };
        report.tools = ScanTools::of(kinds);
        report.tools_unknown = kinds.failure.is_some() && kinds.discovered_at.is_none();
        report.reading = (self.due && !waits) || self.reading.is_some() || self.place;
        report.reading_whole = self.reading_wholes.is_some() || (!self.queue.is_empty() && !waits);
        if let Some(kept) = self.kept.as_ref().filter(|_| self.board.is_some()) {
            report.read_at = Some(kept.at);
            report.nothing_read = !kept.lists.answered && !kept.gaps.is_empty();
            report.gaps.clone_from(&kept.gaps);
        }
        report
    }

    fn tab(&self, sees: Sees<'_>, waits: bool) -> Option<WorkloadScans> {
        let open = self.open.as_ref()?;
        let mut scans = match &open.scans {
            Some(scans) => WorkloadScans::clone(scans),
            None => WorkloadScans::new(open.key.clone()),
        };
        scans.tools = ScanTools::of(sees.kinds.kinds());
        scans.reading = (open.due && !waits) || open.reading.is_some();
        Some(scans)
    }

    /// Sends what waits to `sink`, tagged with `generation`, when it has room. Returns
    /// whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        if let Some(report) = self.outbox.take() {
            let body = Event::ScansUpdated { report };
            match sink.try_send(EventMessage { generation, body }) {
                Some(EventMessage {
                    body: Event::ScansUpdated { report },
                    ..
                }) => self.outbox = Some(report),
                _ => sent = true,
            }
        }
        if let Some(scans) = self.tab_outbox.take() {
            let body = Event::WorkloadScansUpdated { scans };
            match sink.try_send(EventMessage { generation, body }) {
                Some(EventMessage {
                    body: Event::WorkloadScansUpdated { scans },
                    ..
                }) => self.tab_outbox = Some(scans),
                _ => sent = true,
            }
        }
        sent
    }
}

/// The whole reports, of those of a reading that the network cut, that it kept from being read.
pub(crate) fn cut_of<T>(
    reports: &[(ReportRef, Result<T, GapWhy>)],
) -> impl Iterator<Item = ReportRef> {
    (reports.iter())
        .filter(|(_, read)| read.as_ref().is_err_and(|why| why.may_pass()))
        .map(|(at, _)| at.clone())
}

/// Whether what was read at `at` must be read again.
pub(crate) fn is_old(at: UnixMillis, now: UnixMillis) -> bool {
    is_due(Some(at), now, FRESH_MS)
}

#[cfg(test)]
mod tests;
