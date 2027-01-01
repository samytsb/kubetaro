//! The host side of the incident report ([`kd_api::incident`], rules Y): what it is told, and
//! when the log is read. Private: it uses kd-core.
//!
//! The live host owns one [`IncidentHost`] on its engine thread. Nothing is looked for until the
//! dialog opens:
//! - the question is answered at once with what the engine holds, as it is then: the report is
//!   the picture of one instant, and does not move while it is read;
//! - the log of the container that fails is read once. Without a connection, or when the session
//!   ends meanwhile, the answer says so: the dialog never waits for a read that cannot come;
//! - closing the dialog stops the read.

use kd_api::incident::{IncidentFacts, IncidentLog, IncidentRequest};
use kd_api::{Code, Command, Event, EventMessage, Generation, Params};
use kd_core::assistant::redact::redact;
use kd_core::incident::{Held, Span, held};
use kd_core::model::State;
use kd_core::pod_logs::LogRequest;

use crate::detail::EventSink;
use crate::incident::Hidden;

/// [`crate::incident::hide`].
pub(crate) fn hide(text: &str) -> Hidden {
    let redacted = redact(text);
    Hidden {
        text: redacted.text,
        count: redacted.hidden,
    }
}

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IncidentTask {
    /// Read this log; answer an [`IncidentInput`].
    Read {
        /// Number of the read.
        id: u64,
        /// The container and its run.
        request: LogRequest,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered.
#[derive(Debug)]
pub(crate) struct IncidentInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// The lines, or why there are none.
    pub(crate) log: IncidentLog,
}

/// The request of a command for [`IncidentHost::handle`].
pub(crate) fn incident_request(command: &Command) -> Option<&IncidentRequest> {
    match command {
        Command::Incident { request } => Some(request),
        _ => None,
    }
}

/// The log that cannot be read without a connection. No parameter: the server never goes into
/// a report.
pub(crate) fn unreachable() -> IncidentLog {
    IncidentLog::Failed {
        code: Code::WatchUnreachable,
        params: Params::new(),
    }
}

/// The report of the dialog and what it is told.
#[derive(Debug, Default)]
pub(crate) struct IncidentHost {
    last_id: u64,
    /// What was told, while the dialog waits for the log.
    waiting: Option<Box<IncidentFacts>>,
    /// The number of the read in flight.
    reading: Option<u64>,
    outbox: Option<Box<IncidentFacts>>,
}

crate::host::forgets!(IncidentHost);

impl IncidentHost {
    /// Nothing asked.
    pub(crate) fn new() -> Self {
        IncidentHost::default()
    }

    /// Takes a request of the dialog, with what the app holds. A `stale` one (of another
    /// context) only stops.
    pub(crate) fn handle(
        &mut self,
        request: &IncidentRequest,
        stale: bool,
        connected: bool,
        state: &State,
    ) -> Option<IncidentTask> {
        let stopped = self.reading.take().map(|_| IncidentTask::Cancel);
        self.waiting = None;
        self.outbox = None;
        let IncidentRequest::Ask {
            id,
            objects,
            since,
            until,
        } = request
        else {
            return stopped;
        };
        if stale {
            return stopped;
        }
        let span = Span {
            since: *since,
            until: *until,
        };
        let Held {
            events,
            more_events,
            events_refused,
            events_failed,
            container,
            log,
            request,
        } = held(state, objects, span);
        let mut facts = Box::new(IncidentFacts {
            id: *id,
            events,
            more_events,
            events_refused,
            events_failed,
            container: container.map(Box::new),
            log,
        });
        // A newer read stops the one before by itself.
        let task = match request {
            Some(_) if !connected => {
                facts.log = unreachable();
                stopped
            }
            Some(request) => {
                self.last_id += 1;
                self.reading = Some(self.last_id);
                self.waiting = Some(facts.clone());
                Some(IncidentTask::Read {
                    id: self.last_id,
                    request,
                })
            }
            None => stopped,
        };
        self.outbox = Some(facts);
        task
    }

    /// Takes the log; the one nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: IncidentInput) {
        if self.reading == Some(input.id) {
            self.answer(input.log);
        }
    }

    /// The session ended: the log that is being read never comes.
    pub(crate) fn session_ended(&mut self) {
        if self.reading.is_some() {
            self.answer(unreachable());
        }
    }

    fn answer(&mut self, log: IncidentLog) {
        self.reading = None;
        if let Some(mut facts) = self.waiting.take() {
            facts.log = log;
            self.outbox = Some(facts);
        }
    }

    /// Sends what waits to `sink`, tagged with `generation`, when it has room. Returns whether
    /// anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let Some(facts) = self.outbox.take() else {
            return false;
        };
        let message = EventMessage {
            generation,
            body: Event::IncidentUpdated { facts },
        };
        if let Some(EventMessage {
            body: Event::IncidentUpdated { facts },
            ..
        }) = sink.try_send(message)
        {
            self.outbox = Some(facts);
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests;
