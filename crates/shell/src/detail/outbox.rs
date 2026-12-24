//! The detail and log events waiting for room in the event channel.
//!
//! The log lines of the session wait in a [`LogRing`], the oldest dropped first and
//! counted in the `dropped` field of the next [`Event::LogLines`]. Lines go to the UI
//! only while fewer than [`MAX_LOG_EVENTS_WAITING`] events wait in the event channel,
//! at most [`MAX_LINES_PER_EVENT`] lines and [`MAX_BYTES_PER_EVENT`] bytes per event:
//! a slow UI never lets log lines pile up in the channel, the table and chain events
//! keep their room, and the lines the host holds (the ring plus the events in flight)
//! stay within the caps of the log ring, 10 000 lines and 16 MB.
//!
//! How the Pods of a workload are read ([`Event::LogPods`]) goes first, the last value
//! alone. The log states wait in order, each after the lines received before it, so the UI
//! sees "Flux coupé" after the last line. A YAML answer waits on its own (it does not
//! wait for log lines); it is dropped when a newer request or `CloseDetail` comes: it
//! is kept only until it is delivered.

use std::collections::VecDeque;

use kd_api::detail::{LOG_RING_MAX_BYTES, LOG_RING_MAX_LINES, LogLine, LogRing, LogTarget};
use kd_api::{Event, EventMessage, Generation};
use kd_core::engine::EngineChannels;

/// Most lines in one [`Event::LogLines`].
pub(crate) const MAX_LINES_PER_EVENT: usize = 1_000;

/// Most bytes of text in one [`Event::LogLines`] (one line always goes, even a longer
/// one; a line is at most 16 KiB).
pub(crate) const MAX_BYTES_PER_EVENT: usize = 1024 * 1024;

/// Log lines are sent only while fewer events than this wait in the event channel: at
/// most this many [`Event::LogLines`] are ever in flight.
pub(crate) const MAX_LOG_EVENTS_WAITING: usize = 2;

/// Lines the host ring keeps: [`LOG_RING_MAX_LINES`] minus what may be in flight.
const RING_MAX_LINES: usize = LOG_RING_MAX_LINES - MAX_LOG_EVENTS_WAITING * MAX_LINES_PER_EVENT;

/// Bytes the host ring keeps: [`LOG_RING_MAX_BYTES`] minus what may be in flight.
const RING_MAX_BYTES: usize = LOG_RING_MAX_BYTES - MAX_LOG_EVENTS_WAITING * MAX_BYTES_PER_EVENT;

/// Where the events go: the bounded event channel of the host.
pub(crate) trait EventSink {
    /// Number of events waiting, not yet read by the UI.
    fn waiting(&self) -> usize;
    /// Sends `message` if there is room; a full channel hands it back (`Some`).
    fn try_send(&self, message: EventMessage) -> Option<EventMessage>;
}

impl EventSink for EngineChannels {
    fn waiting(&self) -> usize {
        self.events_waiting()
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        self.try_send_or_keep(message)
    }
}

/// A log state waiting, after the lines up to `after_seq`.
#[derive(Debug, Clone)]
struct Waiting {
    after_seq: u64,
    event: Event,
}

/// The lines and events not yet sent.
#[derive(Debug)]
pub(crate) struct DetailOutbox {
    /// The session of the lines, and its container.
    session: Option<(u64, LogTarget)>,
    lines: LogRing,
    /// `lines.dropped()` when the last batch was sent.
    reported_dropped: u64,
    /// Number of the last line queued.
    last_seq: u64,
    /// The log states, in order.
    events: VecDeque<Waiting>,
    /// How the Pods of the workload of the session are read, the last value only.
    pods: Option<Event>,
    /// The YAML answer not yet sent.
    yaml: Option<Event>,
}

impl DetailOutbox {
    /// Nothing waiting.
    pub(crate) fn new() -> Self {
        DetailOutbox {
            session: None,
            lines: new_ring(),
            reported_dropped: 0,
            last_seq: 0,
            events: VecDeque::new(),
            pods: None,
            yaml: None,
        }
    }

    /// A new log session: the lines and log events of the previous one are dropped.
    pub(crate) fn start_session(&mut self, session: u64, target: LogTarget) {
        self.end_session();
        self.session = Some((session, target));
    }

    /// The log session ended: its lines and events are dropped.
    pub(crate) fn end_session(&mut self) {
        self.session = None;
        self.lines = new_ring();
        self.reported_dropped = 0;
        self.last_seq = 0;
        self.events.clear();
        self.pods = None;
    }

    /// Drops everything (`CloseDetail`, another object opened).
    pub(crate) fn clear(&mut self) {
        self.end_session();
        self.yaml = None;
    }

    /// Drops a YAML answer not yet sent (a newer request came).
    pub(crate) fn drop_yaml(&mut self) {
        self.yaml = None;
    }

    /// Queues a YAML answer, in place of one not yet sent.
    pub(crate) fn push_yaml(&mut self, event: Event) {
        self.yaml = Some(event);
    }

    /// Queues a log state, after the lines queued so far.
    pub(crate) fn push_log_event(&mut self, event: Event) {
        self.events.push_back(Waiting {
            after_seq: self.last_seq,
            event,
        });
    }

    /// Queues how the Pods of the session are read, in place of a value not yet sent.
    pub(crate) fn push_pods(&mut self, event: Event) {
        self.pods = Some(event);
    }

    /// Queues one line of the session; the oldest lines go when the ring is full.
    pub(crate) fn push_line(&mut self, line: LogLine) {
        self.last_seq = line.seq;
        self.lines.push(line);
    }

    /// Whether anything waits.
    #[cfg(test)]
    pub(crate) fn has_pending(&self) -> bool {
        !self.lines.is_empty()
            || !self.events.is_empty()
            || self.pods.is_some()
            || self.yaml.is_some()
    }

    /// Sends what waits to `sink`, in order, until it is full (or, for log lines, until
    /// [`MAX_LOG_EVENTS_WAITING`] events wait in it). Returns whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent_any = false;
        for slot in [&mut self.yaml, &mut self.pods] {
            let Some(event) = slot.take() else {
                continue;
            };
            let message = EventMessage {
                generation,
                body: event,
            };
            match sink.try_send(message) {
                Some(kept) => {
                    *slot = Some(kept.body);
                    return sent_any;
                }
                None => sent_any = true,
            }
        }
        loop {
            let limit = self.events.front().map(|waiting| waiting.after_seq);
            let lines_first = self
                .lines
                .iter()
                .next()
                .is_some_and(|line| limit.is_none_or(|after| line.seq <= after));
            if lines_first {
                if sink.waiting() >= MAX_LOG_EVENTS_WAITING
                    || !self.send_lines(generation, limit, sink)
                {
                    return sent_any;
                }
            } else if let Some(waiting) = self.events.pop_front() {
                let message = EventMessage {
                    generation,
                    body: waiting.event,
                };
                if let Some(kept) = sink.try_send(message) {
                    self.events.push_front(Waiting {
                        after_seq: waiting.after_seq,
                        event: kept.body,
                    });
                    return sent_any;
                }
            } else {
                return sent_any;
            }
            sent_any = true;
        }
    }

    /// Sends one batch of lines (up to `limit` when a state waits); returns whether it
    /// went out.
    fn send_lines(
        &mut self,
        generation: Generation,
        limit: Option<u64>,
        sink: &dyn EventSink,
    ) -> bool {
        let Some((session, target)) = self.session.clone() else {
            self.lines.clear();
            return true;
        };
        let mut bytes = 0;
        let batch: Vec<LogLine> = self
            .lines
            .iter()
            .take_while(|line| limit.is_none_or(|after| line.seq <= after))
            .take(MAX_LINES_PER_EVENT)
            .enumerate()
            .take_while(|(index, line)| {
                bytes += line.text.len();
                *index == 0 || bytes <= MAX_BYTES_PER_EVENT
            })
            .map(|(_, line)| line.clone())
            .collect();
        let count = batch.len();
        let message = EventMessage {
            generation,
            body: Event::LogLines {
                session,
                target,
                lines: batch,
                dropped: self.lines.dropped() - self.reported_dropped,
            },
        };
        if sink.try_send(message).is_some() {
            return false;
        }
        self.reported_dropped = self.lines.dropped();
        self.lines.take_front(count);
        true
    }
}

/// The ring of the lines not yet sent.
fn new_ring() -> LogRing {
    LogRing::with_caps(RING_MAX_LINES, RING_MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use kd_api::detail::LogState;
    use kd_api::view::TableId;
    use kd_api::{Kind, ObjectKey, YamlText};
    use kd_core::engine::DEFAULT_EVENT_CAPACITY;

    use super::*;

    /// A channel of `capacity` events that the test empties by hand.
    struct TestSink {
        capacity: usize,
        received: RefCell<Vec<Event>>,
    }

    impl TestSink {
        fn new(capacity: usize) -> Self {
            TestSink {
                capacity,
                received: RefCell::new(Vec::new()),
            }
        }

        /// The UI reads every event waiting.
        fn drain(&self) -> Vec<Event> {
            self.received.take()
        }
    }

    impl EventSink for TestSink {
        fn waiting(&self) -> usize {
            self.received.borrow().len()
        }

        fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
            let mut received = self.received.borrow_mut();
            if received.len() >= self.capacity {
                return Some(message);
            }
            received.push(message.body);
            None
        }
    }

    fn target() -> LogTarget {
        LogTarget {
            object: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
            container: "app".to_string(),
            previous: false,
        }
    }

    fn line(seq: u64) -> LogLine {
        LogLine {
            seq,
            at: None,
            text: format!("line {seq}"),
            truncated: false,
            pod: None,
        }
    }

    fn line_counts(events: &[Event]) -> Vec<usize> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::LogLines { lines, .. } => Some(lines.len()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_slow_ui_loses_the_oldest_lines_and_is_told_how_many() {
        let mut outbox = DetailOutbox::new();
        outbox.start_session(1, target());
        let total = RING_MAX_LINES as u64 + 250;
        for seq in 1..=total {
            outbox.push_line(line(seq));
        }
        outbox.push_log_event(Event::LogState {
            session: 1,
            target: target(),
            state: LogState::Ended,
        });
        // A channel with room, that the UI does not read yet: two batches go, then
        // the lines wait.
        let sink = TestSink::new(DEFAULT_EVENT_CAPACITY);
        assert!(outbox.flush(Generation::default(), &sink));
        assert!(outbox.has_pending());
        let received = sink.drain();
        assert_eq!(
            line_counts(&received),
            [MAX_LINES_PER_EVENT; MAX_LOG_EVENTS_WAITING]
        );
        let Event::LogLines { lines, dropped, .. } = &received[0] else {
            panic!("lines first");
        };
        assert_eq!(*dropped, 250);
        assert_eq!(lines.first().map(|line| line.seq), Some(251));
        let Event::LogLines { dropped, .. } = &received[1] else {
            panic!("lines");
        };
        assert_eq!(*dropped, 0, "dropped lines are told once");

        // The UI reads at each flush: the rest arrives in order, the end state after
        // the last line.
        let mut rest = Vec::new();
        while outbox.has_pending() {
            outbox.flush(Generation::default(), &sink);
            rest.extend(sink.drain());
        }
        let last_line = rest.iter().rev().find_map(|event| match event {
            Event::LogLines { lines, .. } => lines.last().map(|line| line.seq),
            _ => None,
        });
        assert_eq!(last_line, Some(total));
        assert!(matches!(
            rest.last(),
            Some(Event::LogState {
                state: LogState::Ended,
                ..
            })
        ));
    }

    #[test]
    fn a_ui_that_never_reads_keeps_the_log_memory_within_the_caps() {
        let channels = EngineChannels::new(DEFAULT_EVENT_CAPACITY);
        let ui = channels.ui_handles().events;
        let mut outbox = DetailOutbox::new();
        outbox.start_session(1, target());
        // 40 MB of the longest lines (16 KiB), flushed as they come.
        let long = "x".repeat(kd_api::detail::MAX_LOG_LINE_BYTES);
        for seq in 1..=2_500u64 {
            outbox.push_line(LogLine {
                seq,
                at: None,
                text: long.clone(),
                truncated: false,
                pod: None,
            });
            outbox.flush(Generation::default(), &channels);
        }
        // Then many short lines.
        for seq in 2_501..=60_000u64 {
            outbox.push_line(line(seq));
            if seq % 100 == 0 {
                outbox.flush(Generation::default(), &channels);
            }
        }
        // Few log events wait in the channel: the table events still go out.
        assert!(channels.events_waiting() <= MAX_LOG_EVENTS_WAITING);
        let table_event = EventMessage {
            generation: Generation::default(),
            body: Event::ViewPublished {
                table: TableId::Pods,
            },
        };
        assert!(channels.try_send_event(table_event));
        // What the host holds, in the ring and in flight, stays within the caps.
        let mut lines = outbox.lines.len();
        let mut bytes = outbox.lines.bytes();
        for message in ui.try_iter() {
            if let Event::LogLines { lines: batch, .. } = message.body {
                assert!(batch.len() <= MAX_LINES_PER_EVENT);
                let batch_bytes: usize = batch.iter().map(|line| line.text.len()).sum();
                assert!(batch_bytes <= MAX_BYTES_PER_EVENT);
                lines += batch.len();
                bytes += batch_bytes;
            }
        }
        assert!(lines <= LOG_RING_MAX_LINES, "{lines} lines");
        assert!(bytes <= LOG_RING_MAX_BYTES, "{bytes} bytes");
        assert!(outbox.lines.dropped() > 0, "the oldest lines were dropped");
    }

    #[test]
    fn a_yaml_answer_does_not_wait_for_the_log_lines() {
        let mut outbox = DetailOutbox::new();
        outbox.start_session(1, target());
        for seq in 1..=5_000 {
            outbox.push_line(line(seq));
        }
        let sink = TestSink::new(DEFAULT_EVENT_CAPACITY);
        outbox.flush(Generation::default(), &sink);
        assert_eq!(sink.waiting(), MAX_LOG_EVENTS_WAITING);
        outbox.push_yaml(Event::YamlReady {
            key: target().object,
            text: YamlText::new("kind: Pod\n".to_string()),
            metadata_only: false,
        });
        assert!(outbox.flush(Generation::default(), &sink));
        assert!(matches!(sink.drain().last(), Some(Event::YamlReady { .. })));
    }

    #[test]
    fn a_new_session_drops_the_lines_of_the_previous_one() {
        let mut outbox = DetailOutbox::new();
        outbox.start_session(1, target());
        outbox.push_line(line(1));
        outbox.start_session(2, target());
        outbox.push_line(line(1));
        let sink = TestSink::new(DEFAULT_EVENT_CAPACITY);
        outbox.flush(Generation::default(), &sink);
        let sessions: Vec<u64> = sink
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                Event::LogLines { session, .. } => Some(session),
                _ => None,
            })
            .collect();
        assert_eq!(sessions, [2]);
    }
}
