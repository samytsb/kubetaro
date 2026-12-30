//! The host side of the page "Right-sizing" ([`kd_api::sizing`], M11 to M18): when the
//! Prometheus is asked, for which namespaces, and what the page is told. Private: it uses
//! kd-core.
//!
//! The live host owns one [`SizingHost`] on its engine thread. Nothing is read until the page
//! opens, and nothing at all without a Prometheus the user picked:
//! - a pass reads the namespaces in groups, one after the other, those that reserve the most
//!   first. Its first group comes with the autoscalers. After [`GROUPS`] groups it waits for
//!   "Read the rest";
//! - what was read answers for [`FRESH_MS`]; "Refresh" starts another pass whatever its age.
//!   The numbers of the pass before stay until those of the new one replace them;
//! - a group that is too much for the Prometheus is left aside; the second in a row, or any
//!   other failure, stops the pass. Only the user starts it again;
//! - closing the page stops the reading. Another Prometheus forgets everything.
//!
//! The rows are worked out again when the page opens and when a group is answered, not at
//! every change of a Pod: they do not move under the pointer.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::sizing::{
    SizedKind, SizingFailure, SizingProgress, SizingReport, SizingUnread, SizingUnreadable,
    WorkloadSizing,
};
use kd_api::time::{DurationMillis, is_due};
use kd_api::usage_history::PrometheusTarget;
use kd_api::{Command, Event, EventMessage, Generation, ObjectKey, UnixMillis};
use kd_core::model::State;
use kd_core::sizing::{
    Held, Measures, ScalerVersions, Scalers, Template, groups, inventory, is_about_the_group,
    open_row, weigh,
};

use crate::detail::EventSink;
use crate::kinds::KindHost;
use crate::reach::is_cut;

/// How long what was read answers the page.
pub(crate) const FRESH_MS: DurationMillis = 60 * 60_000;

/// The groups read before the user is asked.
pub(crate) const GROUPS: usize = 10;

/// The groups left aside in a row that stop a pass.
const FAILURES: usize = 2;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SizingTask {
    /// Read what the containers of `namespaces` used; answer a [`SizingInput::Group`].
    Read {
        /// Number of the reading.
        id: u64,
        /// The Prometheus.
        target: PrometheusTarget,
        /// The group.
        namespaces: Vec<String>,
        /// List the autoscalers too.
        scalers: Option<ScalerVersions>,
    },
    /// Read a workload; answer a [`SizingInput::Workload`].
    Open {
        /// Number of the reading.
        id: u64,
        /// The kind of the workload.
        kind: SizedKind,
        /// The workload.
        key: ObjectKey,
    },
    /// Forget what is in flight.
    Cancel,
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) enum SizingInput {
    /// A group of namespaces.
    Group {
        /// Number of the reading.
        id: u64,
        /// The autoscalers, when they were asked for.
        scalers: Option<Scalers>,
        /// What was used, or why it is not known.
        result: Result<Measures, SizingFailure>,
    },
    /// The unfolded workload.
    Workload {
        /// Number of the reading.
        id: u64,
        /// What the YAML is made of.
        result: Result<Template, SizingUnreadable>,
    },
}

/// Whether [`SizingHost::handle`] takes `command`.
pub(crate) fn is_sizing_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AskSizing { .. }
            | Command::RefreshSizing
            | Command::ReadMoreSizing
            | Command::UnfoldSizing { .. }
            | Command::LeaveSizing
    )
}

/// What the rows are worked out with, beside what was used.
#[derive(Clone, Copy)]
pub(crate) struct Sees<'a> {
    /// The Pods the app follows.
    pub(crate) state: &'a State,
    /// Whether they were listed.
    pub(crate) holds_pods: bool,
    /// What the cluster serves.
    pub(crate) kinds: &'a KindHost,
    /// What the Nodes offer.
    pub(crate) offered: Option<(u64, u64)>,
}

/// What was read from one Prometheus.
#[derive(Debug)]
struct Kept {
    target: PrometheusTarget,
    measures: Measures,
    scalers: Scalers,
    /// When each namespace was read.
    read_at: BTreeMap<String, UnixMillis>,
    /// When the pass started.
    pass_at: UnixMillis,
    /// The namespaces this pass read.
    fresh: BTreeSet<String>,
    /// The namespaces this pass left aside.
    aside: BTreeSet<String>,
    /// The autoscalers were listed in this pass.
    knows_scalers: bool,
    /// Those kept come from a listing that the network did not cut, in this pass or before.
    has_scalers: bool,
    /// The group to read again for the autoscalers alone, when no other one waits.
    again: Option<Vec<String>>,
}

impl Kept {
    fn new(target: PrometheusTarget, now: UnixMillis) -> Self {
        Kept {
            target,
            measures: Measures::default(),
            scalers: Scalers::default(),
            read_at: BTreeMap::new(),
            pass_at: now,
            fresh: BTreeSet::new(),
            aside: BTreeSet::new(),
            knows_scalers: false,
            has_scalers: false,
            again: None,
        }
    }

    /// Another pass: everything is read again, and what is known stays until then.
    fn start_over(&mut self, now: UnixMillis) {
        self.pass_at = now;
        self.fresh.clear();
        self.aside.clear();
        self.knows_scalers = false;
        self.again = None;
    }

    fn is_old(&self, now: UnixMillis) -> bool {
        is_due(Some(self.pass_at), now, FRESH_MS)
    }
}

/// The reading in flight.
#[derive(Debug)]
struct Reading {
    id: u64,
    namespaces: Vec<String>,
}

/// The unfolded row.
#[derive(Debug)]
struct Open {
    key: ObjectKey,
    /// The number of its reading; `None` until it starts.
    id: Option<u64>,
    read: Option<Result<Template, SizingUnreadable>>,
    /// The network cut it: it is to be read again.
    cut: bool,
}

/// The page and what it shows.
#[derive(Debug, Default)]
pub(crate) struct SizingHost {
    last_id: u64,
    /// The namespaces of the page, while it is open; empty: all of them.
    asked: Option<Vec<String>>,
    kept: Option<Kept>,
    reading: Option<Reading>,
    /// The groups that may still be read before the user is asked, when no namespace is
    /// picked.
    budget: usize,
    /// The same for the namespaces picked.
    picked_budget: usize,
    /// The groups answered since the budget was given.
    done: usize,
    /// The groups left aside in a row.
    failures: usize,
    /// Nothing more is read until the user asks.
    stopped: bool,
    failed: Option<SizingFailure>,
    /// A group must start as soon as it can.
    due: bool,
    /// The groups that wait, this one included, as last counted.
    waiting: usize,
    rows: Vec<WorkloadSizing>,
    /// The workloads of each namespace this pass did not read.
    unread: Vec<SizingUnread>,
    /// The rows must be worked out again.
    weigh: bool,
    open: Option<Open>,
    /// The page must be told again.
    changed: bool,
    outbox: Option<Box<SizingReport>>,
}

crate::host::forgets!(SizingHost);

impl SizingHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        SizingHost::default()
    }

    /// Whether the page is open: otherwise there is nothing to do at a tick.
    pub(crate) fn is_open(&self) -> bool {
        self.asked.is_some()
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        now: UnixMillis,
    ) -> Option<SizingTask> {
        match command {
            Command::AskSizing {
                prometheus,
                namespaces,
            } if !stale && prometheus.is_valid() => self.ask(prometheus, namespaces, now),
            Command::RefreshSizing if !stale && self.asked.is_some() => {
                // A pass that runs goes on: its numbers are as new.
                if self.reading.is_none()
                    && let Some(kept) = &mut self.kept
                {
                    kept.start_over(now);
                    self.go_on();
                }
                None
            }
            Command::ReadMoreSizing if !stale && self.asked.is_some() => {
                if self.reading.is_none()
                    && let Some(kept) = &mut self.kept
                {
                    kept.aside.clear();
                    self.go_on();
                }
                None
            }
            Command::UnfoldSizing { key } if !stale && self.asked.is_some() => {
                self.open = key.clone().map(|key| Open {
                    key,
                    id: None,
                    read: None,
                    cut: false,
                });
                self.changed = true;
                None
            }
            Command::LeaveSizing => self.leave(),
            _ => None,
        }
    }

    fn ask(
        &mut self,
        target: &PrometheusTarget,
        namespaces: &[String],
        now: UnixMillis,
    ) -> Option<SizingTask> {
        let mut task = None;
        let opens = self.asked.is_none();
        if self.kept.as_ref().is_none_or(|kept| kept.target != *target) {
            task = self.reading.take().map(|_| SizingTask::Cancel);
            self.kept = Some(Kept::new(target.clone(), now));
            self.rows.clear();
            self.open = None;
            self.go_on();
        } else if opens {
            if let Some(kept) = &mut self.kept
                && kept.is_old(now)
            {
                kept.start_over(now);
            }
            // What was left aside waits for the user, a failure does not outlive the page.
            self.go_on();
        } else if !self.stopped {
            // The namespaces picked are read at once; that gives nothing to the others.
            self.picked_budget = GROUPS;
            if self.reading.is_none() {
                self.done = 0;
                self.due = true;
            }
        }
        self.asked = Some(namespaces.to_vec());
        self.weigh = true;
        self.changed = true;
        task
    }

    /// Gives the pass its groups.
    fn go_on(&mut self) {
        self.budget = GROUPS;
        self.picked_budget = GROUPS;
        self.done = 0;
        self.failures = 0;
        self.stopped = false;
        self.failed = None;
        self.due = true;
        self.changed = true;
    }

    fn leave(&mut self) -> Option<SizingTask> {
        self.asked = None;
        self.outbox = None;
        self.changed = false;
        self.due = false;
        let opening = self.open.take().is_some_and(|open| open.id.is_some());
        let reading = self.reading.take().is_some();
        (opening || reading).then_some(SizingTask::Cancel)
    }

    /// Whether a reading is due over what is on screen: numbers, or why there are none.
    pub(crate) fn holds(&self) -> bool {
        let is_told = self.failed.is_some() || self.has_numbers();
        (self.due && is_told) || self.open.as_ref().is_some_and(|open| open.cut)
    }

    fn has_numbers(&self) -> bool {
        let kept = self.kept.as_ref();
        kept.is_some_and(|kept| !kept.read_at.is_empty())
    }

    /// The readings to start now, when some are due and the host is `connected`. Then works
    /// out what the page must be told.
    pub(crate) fn tick(
        &mut self,
        connected: bool,
        sees: Sees<'_>,
        now: UnixMillis,
    ) -> Vec<SizingTask> {
        let mut tasks = Vec::new();
        if self.asked.is_none() {
            return tasks;
        }
        // Without the Pods nothing says which namespaces to read.
        let can_read = self.due && connected && sees.holds_pods && self.reading.is_none();
        if can_read || self.weigh {
            let held = inventory(sees.state, now);
            tasks.extend(self.next_group(&held, can_read, sees));
            if std::mem::take(&mut self.weigh) {
                self.work_out(&held, sees);
            }
        }
        tasks.extend(self.read_open(connected));
        if std::mem::take(&mut self.changed) {
            // What was read stays, with its time, until it can be read again.
            let waits = !connected && self.holds();
            self.outbox = self.report(sees, waits).map(Box::new);
        }
        tasks
    }

    /// Counts the groups that wait, and takes the first of them when it `can_read`.
    fn next_group(&mut self, held: &[Held], can_read: bool, sees: Sees<'_>) -> Option<SizingTask> {
        let (kept, asked) = (self.kept.as_mut()?, self.asked.as_ref()?);
        let mut waiting = groups(held, |namespace| {
            (asked.is_empty() || asked.iter().any(|picked| picked == namespace))
                && !kept.fresh.contains(namespace)
                && !kept.aside.contains(namespace)
                && !self
                    .reading
                    .as_ref()
                    .is_some_and(|reading| reading.namespaces.iter().any(|own| own == namespace))
        })
        .into_iter();
        if !can_read {
            self.waiting = waiting.len();
            return None;
        }
        self.due = false;
        self.changed = true;
        let budget = if asked.is_empty() {
            &mut self.budget
        } else {
            &mut self.picked_budget
        };
        let next = if *budget > 0 {
            waiting.next().or_else(|| kept.again.take())
        } else {
            None
        };
        self.waiting = waiting.len();
        let namespaces = next?;
        *budget -= 1;
        self.failed.take_if(|failure| is_cut(failure.code));
        self.last_id += 1;
        self.reading = Some(Reading {
            id: self.last_id,
            namespaces: namespaces.clone(),
        });
        Some(SizingTask::Read {
            id: self.last_id,
            target: kept.target.clone(),
            namespaces,
            scalers: (!kept.knows_scalers).then(|| ScalerVersions::served(sees.kinds.kinds())),
        })
    }

    /// Works the rows out from what is known.
    fn work_out(&mut self, held: &[Held], sees: Sees<'_>) {
        let Some(kept) = &self.kept else {
            return;
        };
        self.rows = weigh(held, &kept.measures, &kept.scalers, sees.offered);
        let mut unread: BTreeMap<&str, u32> = BTreeMap::new();
        for workload in held {
            if !kept.fresh.contains(&workload.namespace) {
                *unread.entry(&workload.namespace).or_default() += 1;
            }
        }
        self.unread = unread
            .into_iter()
            .map(|(namespace, workloads)| SizingUnread {
                namespace: namespace.to_string(),
                workloads,
            })
            .collect();
        self.changed = true;
    }

    /// The reading of the unfolded workload, when its YAML is needed.
    fn read_open(&mut self, connected: bool) -> Option<SizingTask> {
        let open = self
            .open
            .as_mut()
            .filter(|open| open.id.is_none() && (open.read.is_none() || open.cut))?;
        let row = self.rows.iter().find(|row| row.key == open.key)?;
        if !connected || !row.changes() {
            return None;
        }
        self.last_id += 1;
        open.id = Some(self.last_id);
        (open.read, open.cut) = (None, false);
        self.changed = true;
        Some(SizingTask::Open {
            id: self.last_id,
            kind: row.kind,
            key: row.key.clone(),
        })
    }

    /// Takes what the I/O side read; what nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: SizingInput, now: UnixMillis) {
        match input {
            SizingInput::Workload { id, result } => {
                if let Some(open) = &mut self.open
                    && open.id == Some(id)
                {
                    open.read = Some(result);
                    self.changed = true;
                }
            }
            SizingInput::Group {
                id,
                scalers,
                result,
            } => {
                if self.reading.as_ref().is_none_or(|reading| reading.id != id) {
                    return;
                }
                if let Some(reading) = self.reading.take() {
                    self.apply_group(reading.namespaces, scalers, result, now);
                }
            }
        }
    }

    fn apply_group(
        &mut self,
        namespaces: Vec<String>,
        scalers: Option<Scalers>,
        result: Result<Measures, SizingFailure>,
        now: UnixMillis,
    ) {
        let Some(kept) = &mut self.kept else {
            return;
        };
        self.done += 1;
        self.weigh = true;
        self.changed = true;
        if let Some(scalers) = scalers {
            kept.scalers = scalers;
            (kept.knows_scalers, kept.has_scalers) = (true, true);
            kept.again = None;
        }
        match result {
            Ok(measures) => {
                kept.measures.absorb(measures);
                for namespace in namespaces {
                    kept.read_at.insert(namespace.clone(), now);
                    kept.fresh.insert(namespace);
                }
                self.failures = 0;
            }
            Err(failure) => {
                self.failures += 1;
                self.stopped = self.failures >= FAILURES || !is_about_the_group(failure.code);
                if !self.stopped {
                    kept.aside.extend(namespaces);
                }
                self.failed = Some(failure);
            }
        }
        self.due = !self.stopped;
    }

    /// Takes a reading that the network cut: it says nothing of the cluster. What was read
    /// before stays, and the page is to be read again. Returns whether it was waited for.
    pub(crate) fn cut(&mut self, input: SizingInput, now: UnixMillis) -> bool {
        match input {
            SizingInput::Workload { id, .. } => {
                let is_open = |open: &Open| open.id == Some(id);
                if !self.open.as_ref().is_some_and(is_open) {
                    return false;
                }
                self.apply(input, now);
                if let Some(open) = &mut self.open {
                    (open.id, open.cut) = (None, true);
                }
            }
            SizingInput::Group { id, .. }
                if self.reading.as_ref().is_none_or(|reading| reading.id != id) =>
            {
                return false;
            }
            // The numbers are there: the next group lists the autoscalers again. Those known
            // before stay until then; without any, what could be read of them is there.
            SizingInput::Group {
                id,
                scalers,
                result: Ok(measures),
            } => {
                let known = self.kept.as_ref().is_some_and(|kept| kept.has_scalers);
                let again = (self.reading.as_ref()).map(|reading| reading.namespaces.clone());
                let read = SizingInput::Group {
                    id,
                    scalers: scalers.filter(|_| !known),
                    result: Ok(measures),
                };
                self.apply(read, now);
                if let Some(kept) = &mut self.kept {
                    (kept.knows_scalers, kept.has_scalers) = (false, known);
                    kept.again = again;
                }
            }
            SizingInput::Group {
                result: Err(failure),
                ..
            } => {
                self.lose_group();
                if !self.has_numbers() {
                    self.failed = Some(failure);
                }
            }
        }
        true
    }

    /// The group in flight has no answer: it is read again.
    fn lose_group(&mut self) {
        if let Some(reading) = self.reading.take() {
            // It listed the autoscalers too, maybe them alone.
            if let Some(kept) = self.kept.as_mut().filter(|kept| !kept.knows_scalers) {
                kept.again = Some(reading.namespaces);
            }
            self.budget += 1;
            self.picked_budget += 1;
            self.due = true;
            self.changed = true;
        }
    }

    /// The session ended: what is in flight never answers. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        self.lose_group();
        if let Some(open) = &mut self.open
            && open.read.is_none()
        {
            open.id = None;
        }
    }

    fn report(&self, sees: Sees<'_>, waits: bool) -> Option<SizingReport> {
        let (kept, asked) = (self.kept.as_ref()?, self.asked.as_ref()?);
        let running = usize::from(self.reading.is_some());
        let budget = if asked.is_empty() {
            self.budget
        } else {
            self.picked_budget
        };
        let count = |groups: usize| u32::try_from(groups).unwrap_or(u32::MAX);
        let shown = |namespace: &String| asked.is_empty() || asked.contains(namespace);
        Some(SizingReport {
            target: kept.target.clone(),
            reading: ((self.due && !waits) || running > 0).then(|| SizingProgress {
                done: count(self.done),
                total: count(self.done + running + self.waiting.min(budget)),
            }),
            // The oldest of what is shown.
            read_at: self
                .rows
                .iter()
                .filter_map(|row| row.key.namespace.as_ref())
                .filter(|namespace| shown(namespace))
                .filter_map(|namespace| kept.read_at.get(namespace).copied())
                .min(),
            failed: self.failed.clone(),
            gaps: kept.scalers.gaps.clone(),
            unread: self.unread.clone(),
            offered_cpu: sees.offered.map(|(cpu, _)| cpu),
            offered_memory: sees.offered.map(|(_, memory)| memory),
            workloads: self.rows.clone(),
            open: self.open.as_ref().and_then(|open| {
                let row = self.rows.iter().find(|row| row.key == open.key)?;
                let mut shown = open_row(row, open.read.as_ref());
                // Without a change there is no YAML, and nothing is read for it.
                shown.reading &= row.changes();
                Some(shown)
            }),
        })
    }

    /// Sends what waits to `sink`, tagged with `generation`, when it has room. Returns
    /// whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let Some(report) = self.outbox.take() else {
            return false;
        };
        let message = EventMessage {
            generation,
            body: Event::SizingUpdated { report },
        };
        if let Some(EventMessage {
            body: Event::SizingUpdated { report },
            ..
        }) = sink.try_send(message)
        {
            self.outbox = Some(report);
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests;
