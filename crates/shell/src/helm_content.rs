//! The content of the Helm release open in the detail, on the user's request. Private: it
//! uses kd-core.
//!
//! The engine loop owns one [`ReleaseHost`]. It checks a [`Command::ReadRelease`]
//! ([`ReleaseGate`]: a connection, the release open in the detail, a revision of its
//! history), hands the read to the I/O side as a [`KindAction::ReadRelease`], and turns the
//! answer into [`Event::ReleaseShown`] or [`Event::ReleaseFailed`].
//!
//! The generic browser (`crate::kinds`) knows which release is open and tells when it
//! changes; it never holds this host, since the assistant reads the generic browser.
//!
//! Its rules are those of the values of a Secret (`crate::secret_values`):
//! - one revision at a time, one read in flight: a second click while reading sends
//!   nothing, an answer for an older read is dropped (its texts are wiped);
//! - the host never keeps a content: only the release, the revision and the number of the
//!   read in flight. A [`Event::ReleaseShown`] waits in the outbox until the UI channel
//!   has room, and every hide drops it from there first;
//! - the content goes ([`Event::ReleaseHidden`]) on `HideRelease`, when the detail moves
//!   to another object or closes, when any revision of the release changes, and when the
//!   session ends;
//! - nothing here reaches the assistant: what it reads (`assistant_host::Held`) does not
//!   hold this host.

use std::collections::VecDeque;

use kd_api::codes::param;
use kd_api::secret_values::HideReason;
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params};
use kd_core::helm::ContentOutcome;

use crate::detail::EventSink;
use crate::kinds::KindAction;

/// Whether `command` is one of [`ReleaseHost::handle`].
pub(crate) fn is_release_command(command: &Command) -> bool {
    matches!(command, Command::ReadRelease { .. } | Command::HideRelease)
}

/// The answer of a read (its `Debug` form never holds a text).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReleaseInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// The content or the failure.
    pub(crate) outcome: ContentOutcome,
}

/// What decides whether a content may be read now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReleaseGate {
    /// The session is connected.
    pub(crate) connected: bool,
    /// The release is the one open in the detail, and its history holds the revision.
    pub(crate) shown: bool,
}

/// The revision whose content is read or shown.
#[derive(Debug)]
struct Current {
    release: ObjectKey,
    revision: u32,
    /// The number of the read in flight.
    reading: Option<u64>,
}

/// The content of the release of one host. It holds no content.
#[derive(Debug, Default)]
pub(crate) struct ReleaseHost {
    last_id: u64,
    current: Option<Current>,
    outbox: VecDeque<Event>,
}

impl ReleaseHost {
    /// Handles `ReadRelease` or `HideRelease`.
    pub(crate) fn handle(&mut self, command: &Command, gate: ReleaseGate) -> Vec<KindAction> {
        match command {
            Command::ReadRelease { release, revision } => self.read(release, *revision, gate),
            Command::HideRelease => self.purge(HideReason::Asked),
            _ => Vec::new(),
        }
    }

    fn read(&mut self, release: &ObjectKey, revision: u32, gate: ReleaseGate) -> Vec<KindAction> {
        let refused = if !gate.shown {
            Some(Code::ProtectedInvalidTarget)
        } else if !gate.connected {
            Some(Code::ProtectedOffline)
        } else {
            None
        };
        if let Some(code) = refused {
            self.outbox.push_back(Event::ReleaseFailed {
                release: release.clone(),
                revision,
                code,
                params: target_params(release),
            });
            return Vec::new();
        }
        let mut actions = Vec::new();
        match &self.current {
            // A double click: the read in flight answers both.
            Some(current)
                if current.release == *release
                    && current.revision == revision
                    && current.reading.is_some() =>
            {
                return Vec::new();
            }
            // Another revision: the UI replaces the one it shows.
            Some(current) if current.release == *release => {
                if current.reading.is_some() {
                    actions.push(KindAction::CancelRelease);
                }
            }
            Some(_) => actions.extend(self.purge(HideReason::Navigation)),
            None => {}
        }
        // A content of an older read never arrives after the new one is asked for.
        self.drop_undelivered();
        self.last_id += 1;
        self.current = Some(Current {
            release: release.clone(),
            revision,
            reading: Some(self.last_id),
        });
        actions.push(KindAction::ReadRelease {
            id: self.last_id,
            release: release.clone(),
            revision,
        });
        actions
    }

    /// Takes what the I/O side answered. An answer for another read than the one in
    /// flight is dropped (its texts are wiped as they are dropped).
    pub(crate) fn apply(&mut self, input: ReleaseInput) {
        let ReleaseInput { id, outcome } = input;
        let Some(current) = self
            .current
            .as_mut()
            .filter(|current| current.reading == Some(id))
        else {
            return;
        };
        current.reading = None;
        let (release, revision) = (current.release.clone(), current.revision);
        self.outbox.push_back(match outcome {
            ContentOutcome::Read(content) => Event::ReleaseShown {
                release,
                revision,
                content,
            },
            ContentOutcome::Failed { code, params } => {
                self.current = None;
                Event::ReleaseFailed {
                    release,
                    revision,
                    code,
                    params,
                }
            }
        });
    }

    /// The detail moved: `open` is the object now open (`None`: closed).
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Vec<KindAction> {
        if self
            .current
            .as_ref()
            .is_some_and(|current| open != Some(&current.release))
        {
            return self.purge(HideReason::Navigation);
        }
        Vec::new()
    }

    /// A revision of the release open in the detail changed, came or went.
    pub(crate) fn changed(&mut self) -> Vec<KindAction> {
        self.purge(HideReason::Changed)
    }

    /// The session ended (connection lost, state rebuilt).
    pub(crate) fn session_ended(&mut self) -> Vec<KindAction> {
        self.purge(HideReason::SessionEnded)
    }

    /// The content goes: a read in flight is forgotten, a content not yet delivered never
    /// leaves the host, and the UI is told why.
    fn purge(&mut self, reason: HideReason) -> Vec<KindAction> {
        let Some(current) = self.current.take() else {
            return Vec::new();
        };
        self.drop_undelivered();
        self.outbox.push_back(Event::ReleaseHidden {
            release: current.release,
            reason,
        });
        if current.reading.is_some() {
            vec![KindAction::CancelRelease]
        } else {
            Vec::new()
        }
    }

    fn drop_undelivered(&mut self) {
        self.outbox
            .retain(|event| !matches!(event, Event::ReleaseShown { .. }));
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

/// The namespace and the name of a release, for a refusal.
fn target_params(release: &ObjectKey) -> Params {
    let mut params = Params::from([
        (param::KIND.to_string(), kd_api::helm::KIND_NAME.to_string()),
        (param::NAME.to_string(), release.name.clone()),
    ]);
    if let Some(namespace) = &release.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use kd_api::helm::{ReleaseContent, release_key};

    use super::*;

    const OPEN: ReleaseGate = ReleaseGate {
        connected: true,
        shown: true,
    };

    struct Sink(RefCell<Vec<Event>>);

    impl EventSink for Sink {
        fn waiting(&self) -> usize {
            0
        }

        fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
            self.0.borrow_mut().push(message.body);
            None
        }
    }

    fn sent(host: &mut ReleaseHost) -> Vec<Event> {
        let sink = Sink(RefCell::new(Vec::new()));
        host.flush(Generation::default(), &sink);
        sink.0.take()
    }

    fn read(host: &mut ReleaseHost, revision: u32, gate: ReleaseGate) -> Vec<KindAction> {
        host.handle(
            &Command::ReadRelease {
                release: release_key("shop", "web"),
                revision,
            },
            gate,
        )
    }

    fn answer(id: u64) -> ReleaseInput {
        let outcome = ContentOutcome::Read(Box::new(ReleaseContent {
            chart: None,
            description: None,
            notes: None,
            user_values: None,
            all_values: None,
            objects: Vec::new(),
            more_objects: 0,
        }));
        ReleaseInput { id, outcome }
    }

    #[test]
    fn a_read_needs_a_connection_and_the_open_release() {
        let refused = [
            (true, false, Code::ProtectedInvalidTarget),
            (false, true, Code::ProtectedOffline),
        ];
        for (connected, shown, expected) in refused {
            let mut host = ReleaseHost::default();
            assert!(read(&mut host, 2, ReleaseGate { connected, shown }).is_empty());
            let events = sent(&mut host);
            assert!(
                matches!(&events[..], [Event::ReleaseFailed { code, .. }] if *code == expected),
                "{events:?}"
            );
        }
    }

    /// Another revision asked for while one is read: the first read stops, and its answer
    /// is dropped if it still comes.
    #[test]
    fn only_the_last_read_asked_for_answers() {
        let mut host = ReleaseHost::default();
        assert_eq!(read(&mut host, 2, OPEN).len(), 1);
        assert!(read(&mut host, 2, OPEN).is_empty(), "a double click");
        let actions = read(&mut host, 1, OPEN);
        assert!(
            matches!(
                &actions[..],
                [
                    KindAction::CancelRelease,
                    KindAction::ReadRelease { revision: 1, .. }
                ]
            ),
            "{} actions",
            actions.len()
        );
        host.apply(answer(1));
        assert!(sent(&mut host).is_empty());
        host.apply(answer(2));
        let events = sent(&mut host);
        assert!(
            matches!(&events[..], [Event::ReleaseShown { revision: 1, .. }]),
            "{events:?}"
        );
    }

    /// A content that waits for room in the channel goes with everything that hides it.
    #[test]
    fn a_hide_drops_the_content_that_was_not_sent_yet() {
        type Hide = fn(&mut ReleaseHost) -> Vec<KindAction>;
        let hides: [(Hide, HideReason); 4] = [
            (ReleaseHost::changed, HideReason::Changed),
            (ReleaseHost::session_ended, HideReason::SessionEnded),
            (|host| host.navigated(None), HideReason::Navigation),
            (
                |host| host.handle(&Command::HideRelease, OPEN),
                HideReason::Asked,
            ),
        ];
        for (hide, expected) in hides {
            let mut host = ReleaseHost::default();
            read(&mut host, 2, OPEN);
            host.apply(answer(1));
            assert!(hide(&mut host).is_empty());
            let events = sent(&mut host);
            assert!(
                matches!(&events[..], [Event::ReleaseHidden { reason, .. }] if *reason == expected),
                "{events:?}"
            );
            // Nothing left to hide, and an answer that comes later is dropped.
            assert!(hide(&mut host).is_empty());
            host.apply(answer(1));
            assert!(sent(&mut host).is_empty());
        }
    }

    #[test]
    fn the_content_stays_while_its_release_is_open() {
        let mut host = ReleaseHost::default();
        read(&mut host, 2, OPEN);
        assert!(host.navigated(Some(&release_key("shop", "web"))).is_empty());
        assert!(sent(&mut host).is_empty());
        assert_eq!(host.navigated(Some(&release_key("shop", "api"))).len(), 1);
        assert_eq!(sent(&mut host).len(), 1);
    }
}
