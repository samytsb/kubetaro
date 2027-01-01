//! The host side of the page of the access rights ([`kd_api::access`], Q1 to Q8): when the
//! roles and the bindings are read, and what the page is told. Private: it uses kd-core.
//!
//! The live host owns one [`AccessHost`] on its engine thread. Nothing is read until the
//! page asks something:
//! - the first question reads; the next ones are answered from what was read, at once, for
//!   [`FRESH_MS`]. "Refresh" reads again whatever its age;
//! - one reading at a time. It goes on when the question changes: the answer is worked out
//!   again from the same roles and bindings. Closing the page stops it;
//! - when the whole cluster is refused, the namespaces of the question, of its account and
//!   of the context are read by themselves: a question about another one reads again;
//! - an old answer stays on the page while a new reading runs.

use kd_api::access::{AccessAnswer, AccessQuery, AccessReport, Account, AccountKind};
use kd_api::time::DurationMillis;
use kd_api::{Code, Command, Event, EventMessage, Generation, UnixMillis};
use kd_core::access_rights::{MAX_NAMESPACES, Reading, Served, account, who};
use kd_core::model::PodIndex;

use crate::detail::EventSink;
use crate::kinds::KindHost;

/// How long what was read answers the questions.
pub(crate) const FRESH_MS: DurationMillis = 5 * 60_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AccessTask {
    /// Read the roles and the bindings; answer an [`AccessInput`].
    Read {
        /// Number of the reading.
        id: u64,
        /// The namespaces to read by themselves when the whole cluster is refused.
        namespaces: Vec<String>,
    },
    /// Forget the reading in flight.
    Cancel,
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) struct AccessInput {
    /// Number of the reading.
    pub(crate) id: u64,
    /// What came of it.
    pub(crate) reading: Reading,
}

/// Whether [`AccessHost::handle`] takes `command`.
pub(crate) fn is_access_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AskAccess { .. } | Command::RefreshAccess | Command::LeaveAccess
    )
}

/// What the answers are worked out with, beside the roles and the bindings.
#[derive(Clone, Copy)]
pub(crate) struct Sees<'a> {
    /// What the cluster serves.
    pub(crate) kinds: &'a KindHost,
    /// The Pods the app follows.
    pub(crate) pods: &'a PodIndex,
    /// The namespace the context names.
    pub(crate) context_namespace: Option<&'a str>,
}

/// The roles and the bindings as they were read.
#[derive(Debug)]
struct Kept {
    at: UnixMillis,
    reading: Reading,
    accounts: Vec<Account>,
    /// The network cut it.
    cut: bool,
}

/// The questions of the page and what answers them.
#[derive(Debug, Default)]
pub(crate) struct AccessHost {
    last_id: u64,
    /// The question of the page, while it is open.
    query: Option<AccessQuery>,
    kept: Option<Kept>,
    /// The namespaces the last reading asked for by themselves, those of its question first:
    /// [`MAX_NAMESPACES`] at most.
    asked: Vec<String>,
    /// A reading must start as soon as the host is connected.
    due: bool,
    /// The number of the reading in flight.
    reading: Option<u64>,
    /// The page must be told again.
    changed: bool,
    outbox: Option<Box<AccessReport>>,
}

crate::host::forgets!(AccessHost);

impl AccessHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        AccessHost::default()
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        now: UnixMillis,
    ) -> Option<AccessTask> {
        match command {
            Command::AskAccess { query } if !stale => {
                self.query = Some(query.clone());
                self.changed = true;
                self.due |= self.reading.is_none() && self.is_old(now);
                None
            }
            Command::RefreshAccess if !stale && self.query.is_some() => {
                self.changed = true;
                self.due |= self.reading.is_none();
                None
            }
            Command::LeaveAccess => {
                self.query = None;
                self.outbox = None;
                self.changed = false;
                self.due = false;
                // It answers nothing: the page reads again when it opens.
                self.kept.take_if(|kept| kept.cut);
                self.reading.take().map(|_| {
                    // Stopped before it read them.
                    self.asked.clear();
                    AccessTask::Cancel
                })
            }
            _ => None,
        }
    }

    /// Whether there is nothing, or nothing recent enough, to answer with.
    fn is_old(&self, now: UnixMillis) -> bool {
        self.kept
            .as_ref()
            // The clock may go back.
            .is_none_or(|kept| now < kept.at || now - kept.at >= FRESH_MS)
    }

    /// The namespaces a reading must hold, without a duplicate: those the question picks or the
    /// one of its account, then the one of the context. [`MAX_NAMESPACES`] at most.
    fn wanted(&self, sees: Sees<'_>) -> Vec<String> {
        let picked: &[String] = match &self.query {
            Some(AccessQuery::Who { namespaces, .. }) => namespaces,
            Some(AccessQuery::Account { account, .. })
                if account.kind == AccountKind::ServiceAccount =>
            {
                std::slice::from_ref(&account.namespace)
            }
            _ => &[],
        };
        let mut wanted: Vec<String> = Vec::new();
        for namespace in picked
            .iter()
            .map(String::as_str)
            .chain(sees.context_namespace)
        {
            if !namespace.is_empty() && !wanted.iter().any(|own| own == namespace) {
                wanted.push(namespace.to_string());
            }
        }
        wanted.truncate(MAX_NAMESPACES);
        wanted
    }

    /// Whether the page has an answer, that a reading would replace.
    pub(crate) fn holds(&self) -> bool {
        self.kept.is_some()
    }

    /// The reading to start now, when one is due and the host is `connected`. Then works
    /// out what the page must be told.
    pub(crate) fn tick(&mut self, connected: bool, sees: Sees<'_>) -> Option<AccessTask> {
        self.query.as_ref()?;
        let wanted = self.wanted(sees);
        // Some of the cluster was refused: only the namespaces asked for were read.
        let refused = self.kept.as_ref().is_some_and(|kept| {
            kept.reading
                .gaps
                .iter()
                .any(|gap| gap.list.is_namespaced() && gap.code == Code::AccessForbidden)
        });
        let missing = wanted
            .iter()
            .any(|namespace| !self.asked.contains(namespace));
        if refused && missing && self.reading.is_none() {
            self.due = true;
        }
        let task = (self.due && connected && self.reading.is_none()).then(|| {
            self.due = false;
            self.changed = true;
            self.last_id += 1;
            self.reading = Some(self.last_id);
            // Those of this question first, then the ones read before.
            let mut namespaces = wanted;
            for namespace in std::mem::take(&mut self.asked) {
                if !namespaces.contains(&namespace) {
                    namespaces.push(namespace);
                }
            }
            namespaces.truncate(MAX_NAMESPACES);
            self.asked.clone_from(&namespaces);
            AccessTask::Read {
                id: self.last_id,
                namespaces,
            }
        });
        if std::mem::take(&mut self.changed) {
            // What was read stays, with its time, until it can be read again.
            let waits = !connected && self.holds();
            self.outbox = self.report(sees, waits).map(Box::new);
        }
        task
    }

    /// Takes what the I/O side read; a reading nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: AccessInput, now: UnixMillis) {
        if self.reading != Some(input.id) {
            return;
        }
        self.reading = None;
        self.changed = true;
        self.kept = Some(Kept {
            at: now,
            accounts: input.reading.rbac.accounts(),
            reading: input.reading,
            cut: false,
        });
    }

    /// Takes a reading that the network cut: it says nothing of the cluster. What was read
    /// before stays, and the page is to be read again. Returns whether it was waited for.
    pub(crate) fn cut(&mut self, input: AccessInput, now: UnixMillis) -> bool {
        if self.reading != Some(input.id) {
            return false;
        }
        if self.kept.is_some() {
            self.reading = None;
            self.changed = true;
            // They were not read.
            self.asked.clear();
        } else {
            self.apply(input, now);
            if let Some(kept) = &mut self.kept {
                kept.cut = true;
            }
        }
        self.due = true;
        true
    }

    /// The session ended: a reading in flight never answers. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        if self.reading.take().is_some() {
            self.due = true;
            self.changed = true;
        }
    }

    fn report(&self, sees: Sees<'_>, waits: bool) -> Option<AccessReport> {
        let query = self.query.clone()?;
        let mut report = AccessReport {
            reading: (self.due && !waits) || self.reading.is_some(),
            read_at: None,
            gaps: Vec::new(),
            answer: None,
            accounts: Vec::new(),
            you: None,
            query,
        };
        let Some(kept) = &self.kept else {
            return Some(report);
        };
        let rbac = &kept.reading.rbac;
        report.answer = Some(match &report.query {
            AccessQuery::Who {
                question,
                namespaces,
            } => AccessAnswer::Who(who(rbac, question, namespaces)),
            AccessQuery::Account {
                account: asked,
                groups,
            } => {
                let served = Served::of(&sees.kinds.kinds().kinds);
                let mut answer = account(rbac, &served, asked, groups);
                if asked.kind == AccountKind::ServiceAccount {
                    answer.pods = sees
                        .pods
                        .pods_of_service_account(&asked.namespace, &asked.name)
                        .len();
                }
                AccessAnswer::Account(answer)
            }
        });
        report.read_at = Some(kept.at);
        report.gaps.clone_from(&kept.reading.gaps);
        report.accounts.clone_from(&kept.accounts);
        report.you.clone_from(&kept.reading.you);
        Some(report)
    }

    /// Sends what waits to `sink`, tagged with `generation`, when it has room. Returns
    /// whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let Some(report) = self.outbox.take() else {
            return false;
        };
        let message = EventMessage {
            generation,
            body: Event::AccessUpdated { report },
        };
        if let Some(EventMessage {
            body: Event::AccessUpdated { report },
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
