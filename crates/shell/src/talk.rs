//! The host side of the page "Who can talk to whom" ([`kd_api::talk`], E1 to E12): when the
//! policies are read, and what the page is told. Private: it uses kd-core.
//!
//! The live host owns one [`TalkHost`] on its engine thread. Nothing is read until the page
//! asks something:
//! - a question reads what it needs and what was not read yet: the policies and the labels of
//!   the namespaces of its two ends, then the network of the Pod each end is judged by. What
//!   was read answers the next questions for [`FRESH_MS`]; "Refresh" reads again whatever its
//!   age, and the answer before stays until then;
//! - one reading at a time. The question can change while it runs: what the new one needs is
//!   read after it. Closing the page stops it;
//! - the answer is worked out when something is asked or read, and when the Pods come, not at
//!   every change of a Pod: it is the one of the time it shows.

use std::collections::BTreeMap;

use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{TalkEnd, TalkQuery, TalkReport};
use kd_api::time::DurationMillis;
use kd_api::{Command, Event, EventMessage, Generation, ObjectKey, UnixMillis};
use kd_core::model::State;
use kd_core::talk::{OtherKinds, TalkFacts, Wanted, answer, choices, pods_lists};

use crate::detail::EventSink;
use crate::kinds::KindHost;

/// How long what was read answers the questions.
pub(crate) const FRESH_MS: DurationMillis = 5 * 60_000;

/// The readings one question can start. Two are enough: a third one is for a Pod that went
/// away between them.
const READINGS: u8 = 3;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TalkTask {
    /// Read the policies; answer a [`TalkInput`].
    Read {
        /// Number of the reading.
        id: u64,
        /// What the question needs.
        wanted: Wanted,
        /// The policies of another kind the cluster serves.
        others: OtherKinds,
    },
    /// Read the network of these Pods; answer a [`TalkInput`].
    ReadPods {
        /// Number of the reading.
        id: u64,
        /// The Pods.
        pods: Vec<ObjectKey>,
    },
    /// Forget the reading in flight.
    Cancel,
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) struct TalkInput {
    /// Number of the reading.
    pub(crate) id: u64,
    /// What it found.
    pub(crate) facts: TalkFacts,
}

/// Whether [`TalkHost::handle`] takes `command`.
pub(crate) fn is_talk_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AskTalk { .. } | Command::RefreshTalk | Command::LeaveTalk
    )
}

/// What the answers are worked out with, beside what was read.
#[derive(Clone, Copy)]
pub(crate) struct Sees<'a> {
    /// The Pods the app follows.
    pub(crate) state: &'a State,
    /// What the cluster serves.
    pub(crate) kinds: &'a KindHost,
}

/// What was read.
#[derive(Debug)]
struct Kept {
    /// When its oldest part was read.
    at: UnixMillis,
    facts: TalkFacts,
    /// The network cut a part of it.
    cut: bool,
}

/// The question of the page and what answers it.
#[derive(Debug, Default)]
pub(crate) struct TalkHost {
    last_id: u64,
    /// The question, while the page is open.
    query: Option<TalkQuery>,
    kept: Option<Kept>,
    /// What replaces `kept` once it holds all the question needs.
    next: Option<TalkFacts>,
    /// What misses must be read as soon as the host is connected.
    due: bool,
    /// The readings started for this question.
    readings: u8,
    /// The number of the reading in flight.
    reading: Option<u64>,
    /// The network cut a part of what is being read.
    cut: bool,
    /// How the Pods were read at the last tick.
    pods: BTreeMap<Option<String>, ChainRead>,
    /// The page must be told again.
    changed: bool,
    outbox: Option<Box<TalkReport>>,
}

crate::host::forgets!(TalkHost);

impl TalkHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        TalkHost::default()
    }

    /// Whether the page is open: otherwise there is nothing to do at a tick.
    pub(crate) fn is_open(&self) -> bool {
        self.query.is_some()
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        now: UnixMillis,
    ) -> Option<TalkTask> {
        match command {
            Command::AskTalk { query } if !stale => {
                self.query = Some(query.clone());
                if self.reading.is_none() && self.next.is_none() && self.is_old(now) {
                    self.next = Some(TalkFacts::default());
                }
                self.go_on();
                None
            }
            Command::RefreshTalk if !stale && self.is_open() => {
                // One that runs is as new.
                if self.reading.is_none() {
                    self.next = Some(TalkFacts::default());
                    self.go_on();
                }
                None
            }
            Command::LeaveTalk => {
                self.query = None;
                self.next = None;
                self.outbox = None;
                self.changed = false;
                self.due = false;
                self.cut = false;
                // It answers nothing: the page reads again when it opens.
                self.kept.take_if(|kept| kept.cut);
                self.reading.take().map(|_| TalkTask::Cancel)
            }
            _ => None,
        }
    }

    fn go_on(&mut self) {
        self.due = true;
        self.readings = 0;
        self.changed = true;
    }

    /// Whether there is nothing, or nothing recent enough, to answer with.
    fn is_old(&self, now: UnixMillis) -> bool {
        self.kept
            .as_ref()
            // The clock may go back.
            .is_none_or(|kept| now < kept.at || now - kept.at >= FRESH_MS)
    }

    /// Whether the question has its answer, that a new reading would replace.
    pub(crate) fn holds(&self, sees: Sees<'_>) -> bool {
        let query = self.query.as_ref().filter(|_| self.next.is_some());
        query.is_some_and(|query| self.covers(query, sees))
    }

    /// Whether what was read answers `query`.
    fn covers(&self, query: &TalkQuery, sees: Sees<'_>) -> bool {
        self.kept.as_ref().is_some_and(|kept| {
            let wanted = kept.facts.missing(Wanted::of(query, sees.state));
            wanted.is_empty() && kept.facts.missing_pods(query, sees.state).is_empty()
        })
    }

    /// The reading to start now, when one is due and the host is `connected`. Then works out
    /// what the page must be told.
    pub(crate) fn tick(
        &mut self,
        connected: bool,
        sees: Sees<'_>,
        now: UnixMillis,
    ) -> Option<TalkTask> {
        let query = self.query.clone()?;
        let pods = pods_lists(sees.state);
        if pods != self.pods {
            self.pods = pods;
            self.go_on();
        }
        let task = if self.due && connected && self.reading.is_none() {
            self.advance(&query, sees, now)
        } else {
            None
        };
        if std::mem::take(&mut self.changed) {
            // What was read stays, with its time, until it can be read again.
            let waits = task.is_none() && self.reading.is_none() && self.holds(sees);
            self.outbox = Some(Box::new(self.report(query, sees, waits)));
        }
        task
    }

    /// Reads what `query` still needs, or keeps what was read when nothing misses.
    fn advance(&mut self, query: &TalkQuery, sees: Sees<'_>, now: UnixMillis) -> Option<TalkTask> {
        let others = OtherKinds::served(sees.kinds.kinds());
        if let Some(kept) = &self.kept
            && kept.facts.missed_kinds()
            && others.known()
            && self.next.is_none()
        {
            // The app knows the kinds of the cluster now: their policies were not read.
            self.next = Some(TalkFacts::default());
        }
        let nothing = TalkFacts::default();
        let known = self.known().unwrap_or(&nothing);
        let wanted = known.missing(Wanted::of(query, sees.state));
        let pods = known.missing_pods(query, sees.state);
        let misses = !wanted.is_empty() || !pods.is_empty();
        self.changed = true;
        if misses && self.readings < READINGS {
            self.readings += 1;
            self.last_id += 1;
            let id = self.last_id;
            self.reading = Some(id);
            return Some(if wanted.is_empty() {
                TalkTask::ReadPods { id, pods }
            } else {
                TalkTask::Read { id, wanted, others }
            });
        }
        self.due = false;
        let cut = std::mem::take(&mut self.cut);
        if let Some(facts) = self.next.take() {
            self.kept = Some(Kept {
                at: now,
                facts,
                cut,
            });
        } else if let Some(kept) = &mut self.kept {
            kept.cut |= cut;
        }
        if cut && !misses {
            // It says why, then is read again.
            self.next = Some(TalkFacts::default());
            self.go_on();
        }
        None
    }

    /// What was read for the question.
    fn known(&self) -> Option<&TalkFacts> {
        let kept = self.kept.as_ref().map(|kept| &kept.facts);
        self.next.as_ref().or(kept)
    }

    /// Takes what the I/O side read; a reading nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: TalkInput) {
        if self.reading != Some(input.id) {
            return;
        }
        self.reading = None;
        self.due = true;
        self.changed = true;
        match (&mut self.next, &mut self.kept) {
            (Some(facts), _) | (None, Some(Kept { facts, .. })) => facts.absorb(input.facts),
            (None, None) => self.next = Some(input.facts),
        }
    }

    /// Takes a reading that the network cut: it says nothing of the cluster. What was read
    /// before stays, and the page is to be read again. Returns whether it was waited for.
    pub(crate) fn cut(&mut self, input: TalkInput, sees: Sees<'_>) -> bool {
        if self.reading != Some(input.id) {
            return false;
        }
        let query = self.query.as_ref();
        if query.is_some_and(|query| self.covers(query, sees)) {
            self.start_over();
        } else {
            self.apply(input);
            self.cut = true;
        }
        true
    }

    /// The session ended: a reading in flight never answers. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        if self.reading.is_some() || self.next.is_some() {
            self.start_over();
        }
    }

    /// Reads again from the start: what was read of an answer not whole yet is of another time.
    fn start_over(&mut self) {
        self.reading = None;
        if self.next.is_some() {
            self.next = Some(TalkFacts::default());
            self.cut = false;
        }
        self.go_on();
    }

    fn report(&self, query: TalkQuery, sees: Sees<'_>, waits: bool) -> TalkReport {
        let mut report = TalkReport {
            reading: self.due && !waits,
            read_at: None,
            nothing_read: false,
            choices: choices(sees.state),
            answer: None,
            gaps: Vec::new(),
            kinds_unknown: false,
            enforcer: None,
            cilium: false,
            query,
        };
        let Some(kept) = &self.kept else {
            return report;
        };
        // While a reading runs, only what answers this very question is shown.
        if self.due && !self.covers(&report.query, sees) {
            return report;
        }
        let answered = answer(&report.query, &kept.facts, sees.state);
        let reads = report
            .query
            .ends()
            .any(|end| matches!(end, TalkEnd::Object { .. }));
        report.read_at = (report.query.is_whole() && reads).then_some(kept.at);
        report.nothing_read = kept.facts.nothing_read();
        report.answer = answered.answer;
        report.gaps = answered.gaps;
        report.kinds_unknown = answered.kinds_unknown;
        report.enforcer = answered.enforcer;
        report.cilium = answered.cilium;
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
            body: Event::TalkUpdated { report },
        };
        if let Some(EventMessage {
            body: Event::TalkUpdated { report },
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
