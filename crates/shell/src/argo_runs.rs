//! The host side of the analyses of a Rollout of Argo Rollouts: the ones of the Rollout open in
//! the detail, with the numbers and the images of its versions. Private: it uses kd-core.
//!
//! The live host owns one [`ArgoRunsHost`] on its engine thread. The UI asks for nothing:
//! - a Rollout with no version in progress and no analysis in its strategy costs no request
//!   (`kd_core::argo_rollout::runs_stamp`), nor does any other kind;
//! - else opening its detail reads them once the Rollout itself is read
//!   ([`ArgoRunsTask::Read`]), and [`Event::RolloutRunsUpdated`] says so, then gives them;
//! - they are read again when what the Rollout says of them changes (a step, a version, the
//!   phase of an analysis), and every [`AGAIN_MS`] while an analysis runs, never less than
//!   [`READ_INTERVAL_MS`] after the last read, one read at a time;
//! - nothing is read once the detail shows another object or closes: the read in flight is
//!   cancelled and its answer dropped;
//! - a read that the network cuts leaves what is on screen, and is made again after
//!   [`AGAIN_MS`];
//! - offline, what was read stays on screen; it is read again when the connection is back.

use std::collections::VecDeque;

use kd_api::argo_rollout::{ANALYSIS_RUNS, RolloutRuns, RolloutRunsState, RolloutRunsUpdate};
use kd_api::resources::ResourceId;
use kd_api::resources::argo::GROUP;
use kd_api::time::has_come;
use kd_api::{Event, EventMessage, Generation, ObjectKey, UnixMillis};
use kd_core::argo_rollout::{is_rollout, runs_stamp};
use kd_core::confirmed::WriteObject;

use crate::detail::EventSink;
use crate::kinds::KindHost;
use crate::reach::is_cut;

/// The least time between the starts of two reads.
const READ_INTERVAL_MS: UnixMillis = 3_000;

/// The time between two reads while an analysis runs: its measurements are not in the Rollout.
const AGAIN_MS: UnixMillis = 10_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ArgoRunsTask {
    /// Read the versions and the analyses of `rollout`; answer [`ArgoRunsInput`] with `id`.
    Read {
        /// Number of the read.
        id: u64,
        /// The Rollout.
        rollout: WriteObject,
        /// The cluster serves the AnalysisRuns.
        served: bool,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered for read `id`.
#[derive(Debug)]
pub(crate) struct ArgoRunsInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// What was read; it says what was refused.
    pub(crate) runs: RolloutRuns,
}

/// The Rollout open in the detail.
#[derive(Debug)]
struct Open {
    key: ObjectKey,
    /// What the Rollout said of its versions and its analyses at the last read.
    stamp: Option<String>,
    /// When to read again though the Rollout says the same.
    again: Option<UnixMillis>,
    /// The number of the read in flight.
    reading: Option<u64>,
    /// No read starts before.
    not_before: UnixMillis,
    /// The analyses are on screen.
    read: bool,
}

impl Open {
    /// Whether a read must start: the Rollout says something else, or an analysis runs.
    fn due(&self, stamp: &str, now: UnixMillis) -> bool {
        let news = self.stamp.as_deref() != Some(stamp);
        let again = self.again.is_some_and(|at| has_come(at, now, AGAIN_MS));
        self.reading.is_none()
            && has_come(self.not_before, now, READ_INTERVAL_MS)
            && (news || again)
    }
}

/// The analyses of the Rollout of the open detail.
#[derive(Debug, Default)]
pub(crate) struct ArgoRunsHost {
    last_id: u64,
    open: Option<Open>,
    outbox: VecDeque<Event>,
}

crate::host::forgets!(ArgoRunsHost);

impl ArgoRunsHost {
    /// No detail open.
    pub(crate) fn new() -> Self {
        ArgoRunsHost::default()
    }

    /// The detail moved: `open` is the object now open (`None`: closed).
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Option<ArgoRunsTask> {
        if self.open.as_ref().map(|held| &held.key) == open && open.is_some() {
            return None;
        }
        let left = self.open.take();
        self.open = open.filter(|key| is_rollout(key.kind)).map(|key| Open {
            key: key.clone(),
            stamp: None,
            again: None,
            reading: None,
            not_before: 0,
            read: false,
        });
        left.and_then(|left| left.reading)
            .map(|_| ArgoRunsTask::Cancel)
    }

    /// The session ended: its read in flight is over, and the next session reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(open) = &mut self.open {
            open.reading = None;
            open.stamp = None;
        }
    }

    /// Whether analyses are on screen, that a read would replace.
    pub(crate) fn holds(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.read)
    }

    /// The read to start now, when one is due and the host is `connected`.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        connected: bool,
        kinds: &KindHost,
    ) -> Option<ArgoRunsTask> {
        let open = self.open.as_mut().filter(|_| connected)?;
        let rollout = kinds.detail_object(&open.key)?;
        let stamp = runs_stamp(rollout)?;
        if !open.due(&stamp, now) {
            return None;
        }
        let kind = kinds.kind_of_key(&open.key)?;
        let uid = rollout
            .pointer("/metadata/uid")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !open.read {
            self.outbox
                .push_back(updated(&open.key, RolloutRunsState::Reading));
        }
        self.last_id += 1;
        open.stamp = Some(stamp);
        open.again = None;
        open.reading = Some(self.last_id);
        open.not_before = now.saturating_add(READ_INTERVAL_MS);
        Some(ArgoRunsTask::Read {
            id: self.last_id,
            rollout: WriteObject {
                group: kind.group.clone(),
                version: kind.version.clone(),
                plural: kind.plural.clone(),
                namespace: open.key.namespace.clone(),
                name: open.key.name.clone(),
                uid: uid.to_string(),
                kind_name: kind.name.clone(),
            },
            served: kinds
                .kinds()
                .get(ResourceId::of(GROUP, ANALYSIS_RUNS))
                .is_some(),
        })
    }

    /// Takes what the I/O side answered; an answer for another read than the one in flight
    /// is dropped.
    pub(crate) fn apply(&mut self, input: ArgoRunsInput, now: UnixMillis) {
        let Some(open) = self
            .open
            .as_mut()
            .filter(|open| open.reading == Some(input.id))
        else {
            return;
        };
        open.reading = None;
        let refused = input.runs.refused.as_ref();
        let was_cut = refused.is_some_and(|refused| is_cut(refused.code));
        open.again = (was_cut || input.runs.moves()).then(|| now.saturating_add(AGAIN_MS));
        if open.read && was_cut {
            // It says nothing of the analyses: the ones on screen stay.
            return;
        }
        open.read = true;
        self.outbox.push_back(updated(
            &open.key,
            RolloutRunsState::Read {
                runs: Box::new(input.runs),
            },
        ));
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

fn updated(key: &ObjectKey, state: RolloutRunsState) -> Event {
    Event::RolloutRunsUpdated {
        update: RolloutRunsUpdate {
            key: key.clone(),
            state,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use kd_api::argo_rollout::{AnalysisRun, RunMoment, RunPhase, RunsRefused};
    use kd_api::{Code, Kind};

    use super::*;

    const NOW: UnixMillis = 1_800_000_000_000;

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

    fn rollout() -> ObjectKey {
        let kind = Kind::Resource(ResourceId::of(GROUP, "rollouts"));
        ObjectKey::namespaced(kind, "shop", "api")
    }

    fn runs(phase: RunPhase) -> RolloutRuns {
        RolloutRuns {
            runs: vec![AnalysisRun {
                name: "api-1".to_string(),
                templates: Vec::new(),
                moment: RunMoment::Background,
                phase,
                message: None,
                started_at: None,
                ended_at: None,
                metrics: Vec::new(),
            }],
            ..RolloutRuns::default()
        }
    }

    /// A host with a read `1` in flight, started at [`NOW`] on the stamp `a`.
    fn reading() -> ArgoRunsHost {
        let mut host = ArgoRunsHost::new();
        assert_eq!(host.navigated(Some(&rollout())), None);
        let open = host.open.as_mut().expect("a Rollout is open");
        open.stamp = Some("a".to_string());
        open.reading = Some(1);
        open.not_before = NOW + READ_INTERVAL_MS;
        host
    }

    fn due(host: &ArgoRunsHost, stamp: &str, now: UnixMillis) -> bool {
        host.open.as_ref().is_some_and(|open| open.due(stamp, now))
    }

    fn sent(host: &mut ArgoRunsHost) -> usize {
        let sink = Sink(RefCell::new(Vec::new()));
        host.flush(Generation::default(), &sink);
        sink.0.take().len()
    }

    #[test]
    fn an_analysis_that_runs_is_read_again_and_one_that_ended_is_not() {
        let mut host = reading();
        let later = NOW + 60 * AGAIN_MS;
        assert!(!due(&host, "b", later), "one read at a time");
        host.apply(
            ArgoRunsInput {
                id: 1,
                runs: runs(RunPhase::Running),
            },
            NOW,
        );
        assert_eq!(sent(&mut host), 1);
        // The Rollout says something else: at once, but never sooner than the interval.
        assert!(!due(&host, "b", NOW + READ_INTERVAL_MS - 1));
        assert!(due(&host, "b", NOW + READ_INTERVAL_MS));
        // It says the same: only because the analysis runs.
        assert!(!due(&host, "a", NOW + AGAIN_MS - 1));
        assert!(due(&host, "a", NOW + AGAIN_MS));
        // The clock was set back.
        assert!(due(&host, "a", NOW - 3_600_000));

        let mut host = reading();
        host.apply(
            ArgoRunsInput {
                id: 1,
                runs: runs(RunPhase::Failed),
            },
            NOW,
        );
        assert!(!due(&host, "a", later));
    }

    /// Read again when the network is back, and shown until then.
    #[test]
    fn what_was_read_holds_through_a_lost_session() {
        let mut host = reading();
        assert!(!host.holds());
        host.apply(
            ArgoRunsInput {
                id: 1,
                runs: runs(RunPhase::Failed),
            },
            NOW,
        );
        host.session_ended();
        assert!(host.holds());
        assert!(due(&host, "a", NOW + READ_INTERVAL_MS));
    }

    /// An analysis that runs is read every 10 s: the network goes before the app says offline.
    #[test]
    fn a_read_that_the_network_cuts_leaves_what_was_read() {
        let failed = |code: Code| RolloutRuns {
            refused: Some(RunsRefused {
                code,
                params: Default::default(),
            }),
            ..RolloutRuns::default()
        };
        let mut host = reading();
        let running = runs(RunPhase::Running);
        host.apply(
            ArgoRunsInput {
                id: 1,
                runs: running,
            },
            NOW,
        );
        assert_eq!(sent(&mut host), 1);
        let mut answers = |id: u64, code: Code| {
            host.open.as_mut().expect("a Rollout is open").reading = Some(id);
            let runs = failed(code);
            host.apply(ArgoRunsInput { id, runs }, NOW);
            (
                sent(&mut host),
                due(&host, "a", NOW + AGAIN_MS - 1),
                due(&host, "a", NOW + AGAIN_MS),
            )
        };
        assert_eq!(answers(2, Code::WatchUnreachable), (0, false, true));
        // The cluster answered: it is said.
        assert_eq!(answers(3, Code::WriteForbidden), (1, false, false));

        // Nothing was read: the page says why, and it is read again.
        let mut host = reading();
        let runs = failed(Code::WatchUnreachable);
        host.apply(ArgoRunsInput { id: 1, runs }, NOW);
        assert_eq!(sent(&mut host), 1);
        assert!(!due(&host, "a", NOW + AGAIN_MS - 1));
        assert!(due(&host, "a", NOW + AGAIN_MS));
    }

    #[test]
    fn leaving_the_rollout_cancels_its_read_and_drops_its_answer() {
        let mut host = reading();
        assert_eq!(host.navigated(Some(&rollout())), None, "the same one");
        assert_eq!(host.navigated(None), Some(ArgoRunsTask::Cancel));
        host.apply(
            ArgoRunsInput {
                id: 1,
                runs: runs(RunPhase::Running),
            },
            NOW,
        );
        assert_eq!(sent(&mut host), 0);
        let pod = ObjectKey::namespaced(Kind::Pod, "shop", "api");
        assert_eq!(host.navigated(Some(&pod)), None);
        assert!(host.open.is_none(), "another kind has none");
    }

    #[test]
    fn a_new_session_reads_again() {
        let mut host = reading();
        host.session_ended();
        assert!(due(&host, "a", NOW + READ_INTERVAL_MS));
    }
}
