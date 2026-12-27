//! The host side of the CPU and memory of the past ([`kd_api::usage_history`]): when the
//! Prometheus of the context is asked. Private: it uses kd-core.
//!
//! The live host owns one [`UsageHistoryHost`] on its engine thread. Nothing is asked until
//! the UI says that the charts of an object show, with the Service the user picked:
//! - the first read waits [`SETTLE_MS`], so that walking a list with the arrow keys asks
//!   for the object where it stops only. Another period of the same object is read at once;
//! - the same period is read again every [`refresh_ms`]: a new point comes no faster;
//! - what was read of the last object stays, one curve per period: going back to it asks for
//!   nothing while it is fresh;
//! - a read that failed is tried again after [`RETRY_MS`]. A Service that refuses, or that is
//!   no Prometheus, is left alone for [`REFUSED_MS`], whatever the object, unless the user
//!   opens the setting meanwhile;
//! - one read at a time: another object, another period or the end of the charts cancels the
//!   one in flight.

use std::collections::VecDeque;

use kd_api::time::DurationMillis;
use kd_api::usage_history::{HistoryState, PrometheusSearch, PrometheusTarget, UsageHistory};
use kd_api::{
    Code, Command, Event, EventMessage, Generation, ObjectKey, OverviewRange, Params, UnixMillis,
};
use kd_core::usage_history::Subject;

use crate::detail::EventSink;
use crate::kinds::KindHost;

const MINUTE_MS: DurationMillis = 60_000;

/// How long an object must show before it is asked for.
pub(crate) const SETTLE_MS: DurationMillis = 300;

/// The time before a read that failed is tried again.
pub(crate) const RETRY_MS: DurationMillis = 2 * MINUTE_MS;

/// How long a Service that refuses is left alone.
pub(crate) const REFUSED_MS: DurationMillis = 10 * MINUTE_MS;

/// The time between two reads of the same period.
pub(crate) fn refresh_ms(range: OverviewRange) -> DurationMillis {
    match range {
        OverviewRange::Hour => 2 * MINUTE_MS,
        OverviewRange::Day => 10 * MINUTE_MS,
        OverviewRange::Week => 60 * MINUTE_MS,
    }
}

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UsageHistoryTask {
    /// Read what `subject` used over `range`; answer [`UsageHistoryInput::Read`].
    Read {
        /// Number of the read.
        id: u64,
        /// The Service to ask.
        target: PrometheusTarget,
        /// The Pod, the Pods or the Node.
        subject: Subject,
        /// The period.
        range: OverviewRange,
    },
    /// Forget the read in flight.
    Cancel,
    /// List the Services that look like a Prometheus; answer [`UsageHistoryInput::Found`].
    Find {
        /// Number of the search.
        id: u64,
    },
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) enum UsageHistoryInput {
    /// Read `id`: the curves, or why they cannot be read.
    Read {
        /// Number of the read.
        id: u64,
        /// What came of it.
        result: Result<UsageHistory, (Code, Params)>,
    },
    /// Search `id`: the Services, or why they cannot be listed.
    Found {
        /// Number of the search.
        id: u64,
        /// What came of it.
        result: Result<Vec<PrometheusTarget>, (Code, Params)>,
    },
}

/// Whether [`UsageHistoryHost::handle`] takes `command`.
pub(crate) fn is_usage_history_command(command: &Command) -> bool {
    matches!(
        command,
        Command::ShowUsageHistory { .. } | Command::HideUsageHistory | Command::FindPrometheus
    )
}

/// The charts that show.
#[derive(Debug)]
struct Shown {
    key: ObjectKey,
    range: OverviewRange,
    target: PrometheusTarget,
    /// What the UI was told last.
    state: HistoryState,
    /// When to read next; `None`: never.
    due: Option<UnixMillis>,
    /// The number of the read in flight.
    reading: Option<u64>,
}

/// What was read of the last object.
#[derive(Debug)]
struct Kept {
    key: ObjectKey,
    target: PrometheusTarget,
    curves: Vec<(OverviewRange, UnixMillis, UsageHistory)>,
}

/// A Service left alone, until when, and why.
#[derive(Debug)]
struct Refused {
    target: PrometheusTarget,
    until: UnixMillis,
    code: Code,
    params: Params,
}

/// The past of the object whose charts show.
#[derive(Debug, Default)]
pub(crate) struct UsageHistoryHost {
    last_id: u64,
    shown: Option<Shown>,
    kept: Option<Kept>,
    refused: Option<Refused>,
    /// The number of the search in flight.
    searching: Option<u64>,
    outbox: VecDeque<Event>,
}

crate::host::forgets!(UsageHistoryHost);

impl UsageHistoryHost {
    /// No chart shows.
    pub(crate) fn new() -> Self {
        UsageHistoryHost::default()
    }

    /// Takes a command of the UI. A `stale` one (of another context) only stops.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        stale: bool,
        connected: bool,
        now: UnixMillis,
    ) -> Option<UsageHistoryTask> {
        match command {
            Command::ShowUsageHistory {
                key,
                range,
                prometheus,
            } if !stale => self.show(key, *range, prometheus, now),
            Command::HideUsageHistory => self.leave(),
            Command::FindPrometheus if !stale => self.find(connected, now),
            _ => None,
        }
    }

    fn show(
        &mut self,
        key: &ObjectKey,
        range: OverviewRange,
        target: &PrometheusTarget,
        now: UnixMillis,
    ) -> Option<UsageHistoryTask> {
        let same_object =
            |held: &ObjectKey, asked: &PrometheusTarget| held == key && asked == target;
        if let Some(shown) = &self.shown
            && same_object(&shown.key, &shown.target)
            && shown.range == range
        {
            // The UI lost what it was told (a new engine): it is told again.
            self.tell();
            return None;
        }
        let another_period = self
            .shown
            .as_ref()
            .is_some_and(|shown| same_object(&shown.key, &shown.target));
        let cancel = self.leave();
        if !self
            .kept
            .as_ref()
            .is_some_and(|kept| same_object(&kept.key, &kept.target))
        {
            self.kept = None;
        }
        let read = self
            .kept
            .iter()
            .flat_map(|kept| &kept.curves)
            .find(|(held, ..)| *held == range);
        let refused = self
            .refused
            .as_ref()
            .filter(|refused| refused.target == *target && refused.until > now);
        let (state, due) = match (read, refused) {
            (Some((_, at, history)), _) => (
                HistoryState::Read {
                    history: history.clone(),
                },
                at.saturating_add(refresh_ms(range)),
            ),
            (None, Some(refused)) => (
                HistoryState::Failed {
                    code: refused.code,
                    params: refused.params.clone(),
                },
                refused.until,
            ),
            (None, None) => {
                let wait = if another_period { 0 } else { SETTLE_MS };
                (HistoryState::Reading, now.saturating_add(wait))
            }
        };
        self.shown = Some(Shown {
            key: key.clone(),
            range,
            target: target.clone(),
            state,
            due: Some(due),
            reading: None,
        });
        self.tell();
        cancel
    }

    /// The charts are gone, or show something else.
    fn leave(&mut self) -> Option<UsageHistoryTask> {
        self.outbox
            .retain(|event| !matches!(event, Event::UsageHistoryUpdated { .. }));
        let shown = self.shown.take()?;
        shown.reading.map(|_| UsageHistoryTask::Cancel)
    }

    /// The user looks for a Prometheus: the one that refused is worth another try.
    fn find(&mut self, connected: bool, now: UnixMillis) -> Option<UsageHistoryTask> {
        self.refused = None;
        if let Some(shown) = &mut self.shown
            && matches!(shown.state, HistoryState::Failed { .. })
        {
            shown.due = Some(now);
        }
        if self.searching.is_some() {
            self.found(PrometheusSearch::Searching);
            return None;
        }
        if !connected {
            self.found(PrometheusSearch::Failed {
                code: Code::WatchUnreachable,
                params: Params::new(),
            });
            return None;
        }
        self.last_id += 1;
        self.searching = Some(self.last_id);
        self.found(PrometheusSearch::Searching);
        Some(UsageHistoryTask::Find { id: self.last_id })
    }

    /// The session ended: what was in flight is over. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(shown) = &mut self.shown
            && shown.reading.take().is_some()
        {
            shown.due = Some(0);
        }
        if self.searching.take().is_some() {
            self.found(PrometheusSearch::Failed {
                code: Code::WatchUnreachable,
                params: Params::new(),
            });
        }
    }

    /// Whether curves are on screen, that a read would replace.
    pub(crate) fn holds(&self) -> bool {
        let shown = self.shown.as_ref();
        shown.is_some_and(|shown| matches!(shown.state, HistoryState::Read { .. }))
    }

    /// The read to start now, when one is due and the host is `connected`.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        connected: bool,
        kinds: &KindHost,
    ) -> Option<UsageHistoryTask> {
        let shown = self.shown.as_mut().filter(|shown| {
            connected
                && shown.reading.is_none()
                && shown
                    .due
                    // Further than any pace: the clock went back.
                    .is_some_and(|due| now >= due || due > now + refresh_ms(OverviewRange::Week))
        })?;
        // Before discovery answered, the built-in kinds hold those that have charts.
        let kind = kinds.kind_of_key(&shown.key)?;
        let Some(subject) = Subject::of(&shown.key, &kind.name) else {
            shown.due = None;
            return None;
        };
        self.last_id += 1;
        shown.reading = Some(self.last_id);
        Some(UsageHistoryTask::Read {
            id: self.last_id,
            target: shown.target.clone(),
            subject,
            range: shown.range,
        })
    }

    /// Takes what the I/O side answered; an answer nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: UsageHistoryInput, now: UnixMillis) {
        match input {
            UsageHistoryInput::Read { id, result } => {
                if self.shown.as_ref().and_then(|shown| shown.reading) == Some(id) {
                    self.read(result, now);
                }
            }
            UsageHistoryInput::Found { id, result } => {
                if self.searching == Some(id) {
                    self.searching = None;
                    self.found(match result {
                        Ok(targets) => PrometheusSearch::Found { targets },
                        Err((code, params)) => PrometheusSearch::Failed { code, params },
                    });
                }
            }
        }
    }

    fn read(&mut self, result: Result<UsageHistory, (Code, Params)>, now: UnixMillis) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        shown.reading = None;
        match result {
            Ok(history) => {
                let kept = self.kept.get_or_insert_with(|| Kept {
                    key: shown.key.clone(),
                    target: shown.target.clone(),
                    curves: Vec::new(),
                });
                kept.curves.retain(|(range, ..)| *range != shown.range);
                kept.curves.push((shown.range, now, history.clone()));
                shown.due = Some(now.saturating_add(refresh_ms(shown.range)));
                shown.state = HistoryState::Read { history };
            }
            Err((code, params)) => {
                let wait = if is_lasting(code) {
                    self.refused = Some(Refused {
                        target: shown.target.clone(),
                        until: now.saturating_add(REFUSED_MS),
                        code,
                        params: params.clone(),
                    });
                    REFUSED_MS
                } else {
                    RETRY_MS
                };
                shown.due = Some(now.saturating_add(wait));
                shown.state = HistoryState::Failed { code, params };
            }
        }
        self.tell();
    }

    /// Tells the UI where the charts stand. What it did not read yet is replaced.
    fn tell(&mut self) {
        let Some(shown) = &self.shown else {
            return;
        };
        self.outbox
            .retain(|event| !matches!(event, Event::UsageHistoryUpdated { .. }));
        self.outbox.push_back(Event::UsageHistoryUpdated {
            key: shown.key.clone(),
            range: shown.range,
            history: shown.state.clone(),
        });
    }

    fn found(&mut self, search: PrometheusSearch) {
        self.outbox
            .retain(|event| !matches!(event, Event::PrometheusFound { .. }));
        self.outbox.push_back(Event::PrometheusFound { search });
    }

    /// Sends what waits to `sink`, tagged with `generation`, while it has room. Returns
    /// whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        while let Some(event) = self.outbox.pop_front() {
            let message = EventMessage {
                generation,
                body: event,
            };
            if let Some(kept) = sink.try_send(message) {
                self.outbox.push_front(kept.body);
                break;
            }
            sent = true;
        }
        sent
    }
}

/// Whether asking again soon, for any object, would give the same answer.
fn is_lasting(code: Code) -> bool {
    matches!(
        code,
        Code::UsageHistoryForbidden
            | Code::UsageHistoryNotFound
            | Code::UsageHistoryRefused
            | Code::UsageHistoryNotPrometheus
    )
}

#[cfg(test)]
mod tests;
