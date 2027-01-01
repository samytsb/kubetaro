//! The host side of the page of the upgrade ([`kd_api::upgrade`], U1 to U9): when the cluster
//! is read, and what the page is told. Private: it uses kd-core.
//!
//! The live host owns one [`UpgradeHost`] on its engine thread. Nothing is read until the page
//! opens:
//! - opening it reads the cluster, and the counter of the deprecated APIs beside it: that one
//!   can be long, and the page does not wait for it. What was read answers for [`FRESH_MS`],
//!   whatever the target;
//! - the manifests of the Helm releases are read on a click, once the releases are known.
//!   Reading the cluster again forgets them: they may have changed too;
//! - closing the page stops what is being read, and forgets a click that was not answered.

use kd_api::time::DurationMillis;
use kd_api::upgrade::{GapWhy, Minor, UpgradeGap, UpgradeRead, UpgradeReport};
use kd_api::{Command, Event, EventMessage, Generation, UnixMillis};
use kd_core::upgrade::{Calls, Known, Manifest, Reading, ReleaseFact, answer};

use crate::detail::EventSink;

/// How long what was read answers.
pub(crate) const FRESH_MS: DurationMillis = 5 * 60_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpgradeTask {
    /// Read the cluster and the counter; answer an [`UpgradeInput`] for each.
    Read {
        /// Number of the reading.
        id: u64,
    },
    /// Read the manifests of these releases.
    Manifests {
        /// Number of the reading they belong to.
        id: u64,
        /// The releases.
        releases: Vec<ReleaseFact>,
    },
    /// Forget what is being read.
    Cancel,
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) struct UpgradeInput {
    /// Number of the reading.
    pub(crate) id: u64,
    /// What came of it.
    pub(crate) part: UpgradePart,
}

/// A part of a reading.
#[derive(Debug)]
pub(crate) enum UpgradePart {
    /// The cluster, and what is missing of it.
    Cluster(Box<Reading>, Vec<UpgradeGap>),
    /// The counter of the deprecated APIs.
    Calls(Result<Calls, UpgradeGap>),
    /// The manifests of the Helm releases.
    Manifests(Vec<Manifest>),
}

/// Whether [`UpgradeHost::handle`] takes `command`.
pub(crate) fn is_upgrade_command(command: &Command) -> bool {
    matches!(
        command,
        Command::AskUpgrade { .. }
            | Command::RefreshUpgrade
            | Command::ReadUpgradeManifests
            | Command::LeaveUpgrade
    )
}

/// The cluster as it was read.
#[derive(Debug)]
struct Kept {
    at: UnixMillis,
    reading: Box<Reading>,
    gaps: Vec<UpgradeGap>,
}

/// The target of the page and what answers it.
#[derive(Debug, Default)]
pub(crate) struct UpgradeHost {
    last_id: u64,
    /// The target asked for, while the page is open.
    asked: Option<Option<Minor>>,
    kept: Option<Kept>,
    calls: Option<Result<Calls, UpgradeGap>>,
    manifests: Option<(Vec<Manifest>, UnixMillis)>,
    /// A reading must start as soon as the host is connected.
    due: bool,
    /// The number of the reading of the cluster in flight, and of the counter.
    reading: Option<u64>,
    reading_calls: Option<u64>,
    /// The manifests were asked for, and are being read.
    manifests_due: bool,
    reading_manifests: Option<u64>,
    /// The counter of the reading in flight, that the network cut.
    cut_calls: Option<Result<Calls, UpgradeGap>>,
    /// The network cut a part of what is on the page.
    cut: bool,
    /// The page must be told again.
    changed: bool,
    outbox: Option<Box<UpgradeReport>>,
}

crate::host::forgets!(UpgradeHost);

impl UpgradeHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        UpgradeHost::default()
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        now: UnixMillis,
    ) -> Option<UpgradeTask> {
        match command {
            Command::AskUpgrade { target } if !stale => {
                self.asked = Some(*target);
                self.changed = true;
                self.due |= self.reading.is_none() && self.is_old(now);
                None
            }
            Command::RefreshUpgrade if !stale && self.asked.is_some() => {
                self.changed = true;
                self.due |= self.reading.is_none();
                None
            }
            Command::ReadUpgradeManifests if !stale && self.asked.is_some() => {
                self.changed = true;
                self.manifests_due |= self.reading_manifests.is_none();
                None
            }
            Command::LeaveUpgrade => {
                self.asked = None;
                self.outbox = None;
                self.changed = false;
                self.due = false;
                // A click that waits for the network has no manifest of now.
                if std::mem::take(&mut self.manifests_due) {
                    self.manifests = None;
                }
                // A counter that was not read to its end is not one: read all again.
                if self.reading_calls.is_some() || std::mem::take(&mut self.cut) {
                    self.kept = None;
                }
                let reading = [
                    self.reading.take(),
                    self.reading_calls.take(),
                    self.reading_manifests.take(),
                ];
                reading
                    .iter()
                    .any(Option::is_some)
                    .then_some(UpgradeTask::Cancel)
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

    /// Whether a reading is due over an answer that is on screen.
    pub(crate) fn holds(&self) -> bool {
        if self.due {
            self.kept.is_some()
        } else {
            self.manifests_due && self.manifests.is_some()
        }
    }

    /// What to read now, when something is due and the host is `connected`. Then works out
    /// what the page must be told.
    pub(crate) fn tick(&mut self, connected: bool) -> Option<UpgradeTask> {
        self.asked?;
        let task = if !connected || self.reading.is_some() {
            None
        } else if self.due {
            self.due = false;
            self.last_id += 1;
            self.reading = Some(self.last_id);
            self.reading_calls = Some(self.last_id);
            self.cut_calls = None;
            // One that runs is of the reading before: the new task stops it.
            self.reading_manifests = None;
            Some(UpgradeTask::Read { id: self.last_id })
        } else if self.manifests_due {
            self.manifests_due = false;
            self.kept.as_ref().map(|kept| {
                self.reading_manifests = Some(self.last_id);
                UpgradeTask::Manifests {
                    id: self.last_id,
                    releases: kept.reading.releases(),
                }
            })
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

    /// Takes what the I/O side read; what nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: UpgradeInput, now: UnixMillis) {
        let waited = match &input.part {
            UpgradePart::Cluster(..) => &mut self.reading,
            UpgradePart::Calls(_) => &mut self.reading_calls,
            UpgradePart::Manifests(_) => &mut self.reading_manifests,
        };
        if *waited != Some(input.id) {
            return;
        }
        *waited = None;
        self.changed = true;
        match input.part {
            UpgradePart::Cluster(reading, gaps) => {
                self.manifests = None;
                if let Some(calls) = self.cut_calls.take() {
                    self.calls = Some(calls);
                }
                // Due already: its counter was cut.
                self.cut = self.due;
                self.kept = Some(Kept {
                    at: now,
                    reading,
                    gaps,
                });
            }
            UpgradePart::Calls(calls) => self.calls = Some(calls),
            UpgradePart::Manifests(manifests) => self.manifests = Some((manifests, now)),
        }
    }

    /// Takes a reading that the network cut: it says nothing of the cluster. What was read
    /// before stays, and the page is to be read again. Returns whether it was waited for.
    pub(crate) fn cut(&mut self, input: UpgradeInput, now: UnixMillis) -> bool {
        let id = Some(input.id);
        if let UpgradePart::Manifests(_) = &input.part {
            if self.reading_manifests != id {
                return false;
            }
            if self.manifests.is_none() {
                self.apply(input, now);
            }
            self.reading_manifests = None;
            self.manifests_due = true;
            self.changed = true;
            return true;
        }
        let waited = match &input.part {
            UpgradePart::Cluster(..) => self.reading == id,
            _ => self.reading_calls == id,
        };
        if !waited {
            return false;
        }
        if self.reading == id && self.kept.is_some() {
            self.reading_calls = None;
            self.changed = true;
            match input.part {
                // The cluster may still answer: it is told then.
                UpgradePart::Calls(calls) => self.cut_calls = Some(calls),
                // Both parts are read again.
                _ => self.reading = None,
            }
        } else {
            self.apply(input, now);
            self.cut = true;
        }
        self.due = true;
        true
    }

    /// The session ended: what is being read never answers. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        let cluster = self.reading.take().is_some();
        let calls = self.reading_calls.take().is_some();
        if calls && !cluster {
            // The cluster read with them stays on the page: nobody counted its calls.
            self.calls = Some(Err(UpgradeGap {
                read: UpgradeRead::Calls,
                why: GapWhy::Unreachable,
                command: None,
                user: None,
            }));
        }
        if cluster || calls {
            self.due = true;
            self.changed = true;
        }
        if self.reading_manifests.take().is_some() {
            self.manifests_due = true;
            self.changed = true;
        }
    }

    fn report(&self, waits: bool) -> UpgradeReport {
        let due = self.due && !waits;
        let mut report = UpgradeReport {
            reading: due || self.reading.is_some(),
            ..UpgradeReport::default()
        };
        let Some(kept) = &self.kept else {
            return report;
        };
        let reading_calls = due || self.reading_calls.is_some();
        // The counter of the reading before does not speak of this one.
        let calls = self.calls.as_ref().filter(|_| !reading_calls);
        report.read_at = Some(kept.at);
        report.gaps.clone_from(&kept.gaps);
        report
            .gaps
            .extend(calls.and_then(|calls| calls.as_ref().err()).cloned());
        report.gaps.sort_by(|a, b| {
            // What the account may not read first: it is the one the user can settle.
            let rank = |gap: &UpgradeGap| gap.why != GapWhy::Forbidden;
            (rank(a), &a.read).cmp(&(rank(b), &b.read))
        });
        let known = Known {
            reading: &kept.reading,
            calls: calls.and_then(|calls| calls.as_ref().ok()),
            reading_calls,
            manifests: self
                .manifests
                .as_ref()
                .map(|(manifests, at)| (manifests.as_slice(), *at)),
            reading_manifests: (self.manifests_due && !waits) || self.reading_manifests.is_some(),
        };
        report.answer = answer(known, self.asked.flatten());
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
            body: Event::UpgradeUpdated { report },
        };
        if let Some(EventMessage {
            body: Event::UpgradeUpdated { report },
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
