//! The host side of the page that compares two sides ([`kd_api::compare`], S1 to S10): when the
//! two are read, and what the page is told. Private.
//!
//! The live host owns one [`CompareHost`] on its engine thread. Nothing is read until the page
//! opens:
//! - two namespaces of the open cluster are read when the page asks for them. What was read
//!   answers for [`FRESH_MS`];
//! - another cluster is only looked up in the kubeconfig, each time the page asks about it: a
//!   click reads it, once. It is never read again by itself, however old the answer is, and a
//!   session that ends does not start it again;
//! - an open cluster that can no longer be reached ends the reading of the other one: there is
//!   nothing to compare it with. New credentials of the open cluster do not;
//! - **a click is for now**: when the open cluster is not connected, the other one is not read,
//!   and nothing waits for the connection. Otherwise its plugin would start long after;
//! - closing the page, or picking another side, stops what is being read.

use kd_api::compare::{
    CompareReport, CompareRequest, ComparedPlace, Comparison, GapWhy, OtherAccess, OtherCluster,
    Side,
};
use kd_api::connection::{ConnectionFailure, ConnectionState, PluginApprovalRequest};
use kd_api::time::DurationMillis;
use kd_api::{Command, Event, EventMessage, Generation, UnixMillis};

use crate::detail::EventSink;

/// How long what was read of the open cluster answers.
pub(crate) const FRESH_MS: DurationMillis = 5 * 60_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CompareTask {
    /// Say how the other cluster would be reached. It contacts nothing and runs nothing.
    LookUp {
        /// Number of the task.
        id: u64,
        /// Its context.
        context: String,
    },
    /// Read the two sides.
    Read {
        /// Number of the task.
        id: u64,
        /// The namespace of the open cluster.
        left: String,
        /// The other side.
        right: ComparedPlace,
    },
    /// The exec plugin that waits may run.
    Approve {
        /// Its fingerprint.
        fingerprint: String,
    },
    /// Forget what is being done: the plugin stops, and the connection closes.
    Cancel,
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) struct CompareInput {
    /// Number of the task.
    pub(crate) id: u64,
    /// What came of it.
    pub(crate) part: ComparePart,
}

/// A step of a task.
#[derive(Debug)]
pub(crate) enum ComparePart {
    /// How the other cluster would be reached.
    Access(OtherAccess),
    /// Its exec plugin waits for an approval.
    Approval(PluginApprovalRequest),
    /// Its credentials are being obtained.
    Connecting(ConnectionState),
    /// It answered: the two sides are being read.
    Reading,
    /// It cannot be reached.
    Failed(ConnectionFailure),
    /// The two sides were read, and the connection to the other cluster is closed.
    Done {
        /// The sides whose namespace does not exist.
        absent: Vec<Side>,
        /// The comparison.
        answer: Box<Comparison>,
    },
}

/// The request inside `command`, when [`CompareHost::handle`] takes it.
pub(crate) fn compare_request(command: &Command) -> Option<&CompareRequest> {
    match command {
        Command::Compare { request } => Some(request),
        _ => None,
    }
}

/// The two sides, as they were read.
#[derive(Debug)]
struct Kept {
    at: UnixMillis,
    absent: Vec<Side>,
    answer: Comparison,
}

impl Kept {
    /// A list did not come: the connection may have been lost.
    fn was_cut(&self) -> bool {
        let mut gaps = self.answer.gaps.iter();
        gaps.any(|gap| matches!(gap.why, GapWhy::Failed | GapWhy::Timeout))
    }
}

/// What the page waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Due {
    #[default]
    Nothing,
    LookUp,
    Read,
}

/// The two sides of the page and what answers it.
#[derive(Debug, Default)]
pub(crate) struct CompareHost {
    last_id: u64,
    /// The page is open.
    open: bool,
    left: String,
    right: ComparedPlace,
    /// Where the other cluster stands, when there is one.
    other: Option<OtherCluster>,
    /// How it would be reached. `None`: not looked up yet, or it cannot be.
    access: Option<OtherAccess>,
    /// It was not read, for the open cluster is not connected.
    not_connected: bool,
    kept: Option<Kept>,
    due: Due,
    /// The number of the task that runs.
    running: Option<u64>,
    /// It reads (it does not only look up).
    reading: bool,
    /// The page must be told again.
    changed: bool,
    outbox: Option<Box<CompareReport>>,
}

crate::host::forgets!(CompareHost);

impl CompareHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        CompareHost::default()
    }

    /// Takes a request of the page. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        request: &CompareRequest,
        stale: bool,
        now: UnixMillis,
    ) -> Option<CompareTask> {
        if *request == CompareRequest::Leave {
            self.open = false;
            self.outbox = None;
            self.changed = false;
            return if self.reading && self.other.is_some() {
                self.give_up()
            } else {
                self.stop()
            };
        }
        if stale {
            return None;
        }
        self.not_connected = false;
        if let CompareRequest::Ask { left, right } = request {
            return self.ask(left, right, now);
        }
        if !self.open {
            return None;
        }
        self.changed = true;
        match request {
            CompareRequest::Read { namespace } if self.other.is_some() => {
                let stopped = self.stop();
                if self.right.namespace != *namespace {
                    self.right.namespace.clone_from(namespace);
                    self.kept = None;
                }
                self.due = Due::Read;
                stopped
            }
            CompareRequest::Refresh if !self.reading && self.kept.is_some() => {
                self.due = Due::Read;
                None
            }
            CompareRequest::Approve { fingerprint } if self.waits_for(fingerprint) => {
                if let Some(access) = &mut self.access {
                    access.approved = true;
                }
                self.other = Some(OtherCluster::Connecting(ConnectionState::Starting));
                let fingerprint = fingerprint.clone();
                Some(CompareTask::Approve { fingerprint })
            }
            CompareRequest::Reject { fingerprint } if self.waits_for(fingerprint) => self.give_up(),
            CompareRequest::Stop if self.other.is_some() && self.reads() => self.give_up(),
            _ => None,
        }
    }

    fn ask(&mut self, left: &str, right: &ComparedPlace, now: UnixMillis) -> Option<CompareTask> {
        let opens = !std::mem::replace(&mut self.open, true);
        self.changed = true;
        if self.left == left && self.right == *right {
            if self.running.is_none() && self.due == Due::Nothing {
                if right.context.is_none() {
                    if self.is_old(now) {
                        self.due = Due::Read;
                    }
                } else if opens || self.access.is_none() {
                    if self.access.is_none() && matches!(self.other, Some(OtherCluster::Failed(_)))
                    {
                        self.other = Some(OtherCluster::Ask);
                    }
                    self.due = Due::LookUp;
                }
            }
            return None;
        }
        let stopped = self.stop();
        let another = self.right.context != right.context;
        self.left = left.to_string();
        self.right = right.clone();
        self.kept = None;
        if right.context.is_none() {
            self.other = None;
            self.access = None;
            self.due = Due::Read;
        } else {
            if another {
                self.access = None;
            }
            self.due = Due::LookUp;
            self.other = Some(OtherCluster::Ask);
        }
        stopped
    }

    /// The two sides are being read, or are about to be.
    fn reads(&self) -> bool {
        self.reading || self.due == Due::Read
    }

    fn waits_for(&self, fingerprint: &str) -> bool {
        matches!(&self.other, Some(OtherCluster::Approval(own)) if own.fingerprint == fingerprint)
    }

    /// The other cluster is not read: the page asks again, or shows what it had. The kubeconfig
    /// and the approvals may have changed since they were looked up.
    fn give_up(&mut self) -> Option<CompareTask> {
        let stopped = self.stop();
        self.other = Some(match self.kept {
            Some(_) => OtherCluster::Closed,
            None => OtherCluster::Ask,
        });
        self.due = Due::LookUp;
        stopped
    }

    fn stop(&mut self) -> Option<CompareTask> {
        self.due = Due::Nothing;
        self.reading = false;
        self.running.take().map(|_| CompareTask::Cancel)
    }

    /// Whether there is nothing, or nothing recent enough, to answer with.
    fn is_old(&self, now: UnixMillis) -> bool {
        self.kept
            .as_ref()
            // The clock may go back.
            .is_none_or(|kept| now < kept.at || now - kept.at >= FRESH_MS)
    }

    /// Whether the page says that the open cluster is not connected, or a reading is due that
    /// would replace an answer, or run the plugin of the other cluster for nothing.
    pub(crate) fn holds(&self) -> bool {
        self.not_connected
            || (self.due == Due::Read && (self.other.is_some() || self.kept.is_some()))
    }

    /// What to do now, when something is due and the host is `connected`. Then works out what
    /// the page must be told.
    pub(crate) fn tick(&mut self, connected: bool) -> Option<CompareTask> {
        if !self.open {
            return None;
        }
        if !connected && self.due == Due::Read && self.other.is_some() {
            self.give_up();
            self.not_connected = true;
            self.changed = true;
        }
        if connected && std::mem::take(&mut self.not_connected) {
            self.changed = true;
        }
        let task = if connected && self.running.is_none() {
            self.next()
        } else {
            None
        };
        self.changed |= task.is_some();
        if std::mem::take(&mut self.changed) {
            // What was read stays, with its time, until it can be read again.
            let waits = !connected && self.holds();
            self.outbox = Some(Box::new(self.report(waits)));
        }
        task
    }

    fn next(&mut self) -> Option<CompareTask> {
        let id = self.last_id + 1;
        let task = match std::mem::take(&mut self.due) {
            Due::Nothing => return None,
            Due::LookUp => CompareTask::LookUp {
                id,
                context: self.right.context.clone()?,
            },
            Due::Read => {
                self.reading = true;
                if self.other.is_some() {
                    self.other = Some(OtherCluster::Connecting(ConnectionState::Starting));
                }
                CompareTask::Read {
                    id,
                    left: self.left.clone(),
                    right: self.right.clone(),
                }
            }
        };
        self.last_id = id;
        self.running = Some(id);
        Some(task)
    }

    /// Takes what the I/O side answered; what nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: CompareInput, now: UnixMillis) {
        if self.running != Some(input.id) {
            return;
        }
        self.changed = true;
        match input.part {
            ComparePart::Access(access) => {
                self.running = None;
                self.access = Some(access);
            }
            ComparePart::Approval(request) => self.other = Some(OtherCluster::Approval(request)),
            ComparePart::Connecting(state) => self.other = Some(OtherCluster::Connecting(state)),
            ComparePart::Reading => {
                if self.other.is_some() {
                    self.other = Some(OtherCluster::Reading);
                }
            }
            ComparePart::Failed(failure) => {
                self.running = None;
                if std::mem::take(&mut self.reading) {
                    self.other = Some(OtherCluster::Failed(failure));
                    self.due = Due::LookUp;
                } else {
                    // The look-up: what the page shows of a reading stays.
                    self.access = None;
                    if self.other == Some(OtherCluster::Ask) {
                        self.other = Some(OtherCluster::Failed(failure));
                    }
                }
            }
            ComparePart::Done { absent, answer } => {
                self.running = None;
                self.reading = false;
                if self.other.is_some() {
                    self.other = Some(OtherCluster::Closed);
                    if !absent.is_empty() {
                        // The page asks for another namespace.
                        self.due = Due::LookUp;
                    }
                }
                self.kept = Some(Kept {
                    at: now,
                    absent,
                    answer: *answer,
                });
            }
        }
    }

    /// The session ended: what is being done never answers, and must stop. The open cluster is
    /// read again once connected; the other one waits for another click.
    ///
    /// Not for an open cluster that only gets new credentials: its session goes on, and so does
    /// the reading.
    pub(crate) fn session_ended(&mut self) -> Option<CompareTask> {
        self.running?;
        self.changed = true;
        if self.reading && self.other.is_some() {
            return self.give_up();
        }
        let due = if self.reading { Due::Read } else { Due::LookUp };
        let stopped = self.stop();
        self.due = due;
        stopped
    }

    /// The open cluster failed while its session goes on: its side cannot be read. The other
    /// cluster is left alone, and the page says why. An answer the failure cut is not one: two
    /// namespaces are read again once connected.
    pub(crate) fn connection_failed(&mut self) -> Option<CompareTask> {
        if self.other.is_some() {
            if !self.reads() {
                return None;
            }
            self.not_connected = true;
            self.changed = true;
            return self.give_up();
        }
        if !self.reading && !self.kept.as_ref().is_some_and(Kept::was_cut) {
            return None;
        }
        self.changed = true;
        let stopped = self.stop();
        self.due = Due::Read;
        stopped
    }

    fn report(&self, waits: bool) -> CompareReport {
        let mut report = CompareReport {
            left: self.left.clone(),
            right: self.right.clone(),
            other: self.other.clone(),
            access: self.access.clone().filter(|_| self.other.is_some()),
            not_connected: self.not_connected,
            reading: self.reads() && !waits,
            ..CompareReport::default()
        };
        if let Some(kept) = &self.kept {
            report.read_at = Some(kept.at);
            report.absent.clone_from(&kept.absent);
            report.answer = kept.absent.is_empty().then(|| kept.answer.clone());
        }
        report
    }

    /// Sends what waits to `sink`, tagged with `generation`, when it has room. Returns
    /// whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let Some(report) = self.outbox.take() else {
            return false;
        };
        let message = EventMessage {
            generation,
            body: Event::CompareUpdated { report },
        };
        if let Some(EventMessage {
            body: Event::CompareUpdated { report },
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
