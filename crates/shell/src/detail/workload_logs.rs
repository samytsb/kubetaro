//! The log session of a workload: one stream per Pod, their lines in one session.
//!
//! [`PodReads`] decides which Pods are read, from what the core holds of them
//! ([`PodsNow`]): no request is made to find them. It is a plain state machine: the
//! detail host gives it the Pods of now ([`PodReads::sync`]) and the news of the streams
//! ([`PodReads::news`]), and does the [`ReadAction`]s it asks for.
//!
//! Rules:
//! - at most [`MAX_LOG_STREAMS`] Pods hold a stream at once: running Pods first, then
//!   the newest. A Pod keeps its place until it leaves or finishes; the Pods left out
//!   are counted ([`LogPods::over_limit`]) and read when a place is free. Finished Pods
//!   are read only among the first [`MAX_LOG_STREAMS`]: a Job with hundreds of them does
//!   not start hundreds of requests;
//! - a container that never started opens nothing; it is read once it starts. A
//!   container that ends and starts again is read again, after its last line;
//! - a followed stream that ends while its container still runs was closed on the way:
//!   it counts as cut, like one that fails;
//! - a Pod that comes joins the session; the stream of a Pod that goes stays open
//!   [`GONE_GRACE_MS`] for its last lines. Both are told once ([`LogPods::change`]);
//! - a first refusal before any line (no right on `pods/log`, offline) stops the whole
//!   session; a later failure is that of one Pod;
//! - the previous run is read once, for the Pods that have one.

use kd_api::detail::{LOG_TAIL_LINES, LogPods, LogPodsChange, LogState, MAX_LOG_STREAMS};
use kd_api::time::is_due;
use kd_api::{Code, Params, UnixMillis};
use kd_core::model::uid::Uid;
use kd_core::pod_logs::{LogStart, ResumePoint};
use kd_core::workload_pods::LogSource;

use super::StreamUpdate;

/// How long the stream of a Pod that is gone stays open for its last lines.
const GONE_GRACE_MS: i64 = 10_000;

/// How long a container may still be said to run after the end of its stream: the watch
/// may tell its end a little later.
const ENDED_GRACE_MS: i64 = 10_000;

/// Pods that come or go less than this apart are told together.
const CHANGE_WINDOW_MS: i64 = 60_000;

/// Most names in one [`LogPodsChange`]: a new one starts beyond.
const MAX_CHANGE_NAMES: usize = 100;

/// Lines asked for at the first open, shared between the Pods: fewer than the host
/// holds for the UI, so that the first answer drops nothing.
const FIRST_LINES: usize = 5_000;

/// Fewest lines asked for one Pod.
const MIN_TAIL_LINES: usize = 100;

/// How long the Pods may stay unknown before the session says so.
const UNKNOWN_PODS_MS: i64 = 20_000;

/// What the core knows of the Pods of the workload now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PodsNow {
    /// The Pods of the namespace are not listed yet.
    Unknown,
    /// They cannot be read: no right to list them, or no connection.
    Unreadable {
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The Pods with the container, in the order they are read.
    Listed(Vec<LogSource>),
}

/// Which run of the container the session reads.
#[derive(Debug, Clone, Copy)]
pub(super) struct Run {
    /// The previous one (`--previous`).
    pub(super) previous: bool,
    /// Its new lines too.
    pub(super) follow: bool,
}

/// What the detail host does for the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadAction {
    /// Open the stream of a Pod.
    Open {
        stream: u64,
        pod: String,
        start: LogStart,
        resume: Option<ResumePoint>,
    },
    /// Close a stream.
    Cancel(u64),
}

/// Where the reading of one Pod is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ReadState {
    Connecting,
    /// The server says the container has not started; the stream asks again.
    Waiting(Option<String>),
    Streaming,
    /// Stopped with the session (paused, or a refusal).
    Held,
    Ended,
    Cut(Code, Params),
    Failed(Code, Params),
}

/// One Pod read.
#[derive(Debug, Clone)]
struct PodRead {
    pod: String,
    uid: Uid,
    /// The stream in flight.
    stream: Option<u64>,
    /// The last line received, for the next open.
    resume: Option<ResumePoint>,
    /// `restartCount` when the stream was opened.
    restarts: u32,
    state: ReadState,
    /// When its container was first seen running after the end of its stream.
    ended_at: Option<UnixMillis>,
    /// When the Pod was seen gone.
    gone_at: Option<UnixMillis>,
}

/// Why the whole session does nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    Paused,
    Failed(Code, Params),
}

/// The Pods of one session.
#[derive(Debug, Clone, Default)]
pub(super) struct PodReads {
    /// The Pods of the workload, as last listed (`None` until then).
    pods: Option<Vec<LogSource>>,
    reads: Vec<PodRead>,
    stop: Option<Stop>,
    change: Option<LogPodsChange>,
    /// When the first `sync` came.
    since: Option<UnixMillis>,
}

/// Gives the numbers of the streams.
pub(super) type NextId<'a> = &'a mut dyn FnMut() -> u64;

impl PodReads {
    /// Compares the Pods of now with those read: what to open and to close.
    pub(super) fn sync(
        &mut self,
        now_pods: PodsNow,
        run: Run,
        now: UnixMillis,
        next_id: NextId<'_>,
    ) -> Vec<ReadAction> {
        let since = *self.since.get_or_insert(now);
        if self.stop.is_some() {
            return Vec::new();
        }
        let mut pods = match now_pods {
            PodsNow::Listed(pods) => pods,
            PodsNow::Unreadable { code, params } => {
                if self.reads.is_empty() {
                    self.stop = Some(Stop::Failed(code, params));
                }
                return Vec::new();
            }
            PodsNow::Unknown => {
                if self.pods.is_none() && is_due(Some(since), now, UNKNOWN_PODS_MS) {
                    self.stop = Some(Stop::Failed(Code::ReadFailed, Params::new()));
                }
                return Vec::new();
            }
        };
        if run.previous {
            if !self.reads.is_empty() {
                return Vec::new();
            }
            let any = !pods.is_empty();
            pods.retain(|pod| pod.has_previous);
            if any && pods.is_empty() {
                self.stop = Some(Stop::Failed(Code::LogsNoPreviousContainer, Params::new()));
                return Vec::new();
            }
        }
        self.note_change(&pods, now);
        let mut actions = self.close_gone(&pods, now);
        self.pods = Some(pods);
        if run.follow && !run.previous {
            self.note_closed(now);
        }
        // Everything was cut: the user resumes.
        if matches!(self.state(None), LogState::Cut { .. }) {
            return actions;
        }
        actions.extend(self.reopen_restarted(next_id));
        actions.extend(self.open_new(next_id));
        actions
    }

    /// Notes the Pods that came and went since the last list.
    fn note_change(&mut self, pods: &[LogSource], now: UnixMillis) {
        let Some(before) = &self.pods else {
            return;
        };
        let missing_from = |from: &[LogSource], of: &[LogSource]| -> Vec<String> {
            of.iter()
                .filter(|pod| !from.iter().any(|other| same_pod(other, pod)))
                .map(|pod| pod.pod.clone())
                .collect()
        };
        let joined = missing_from(before, pods);
        let left = missing_from(pods, before);
        if joined.is_empty() && left.is_empty() {
            return;
        }
        let mut change = self
            .change
            .take()
            .filter(|change| {
                now < change.at + CHANGE_WINDOW_MS
                    && change.joined.len() + change.left.len() < MAX_CHANGE_NAMES
            })
            .unwrap_or_default();
        change.at = now;
        // A Pod that came and went within the window only left.
        change.joined.retain(|pod| !left.contains(pod));
        change.joined.extend(joined);
        change.left.extend(left);
        self.change = Some(change);
    }

    /// Closes the streams of the Pods gone for a while and forgets those Pods.
    fn close_gone(&mut self, pods: &[LogSource], now: UnixMillis) -> Vec<ReadAction> {
        let mut actions = Vec::new();
        self.reads.retain_mut(|read| {
            if pods.iter().any(|pod| read.is(pod)) {
                read.gone_at = None;
                return true;
            }
            let gone_at = *read.gone_at.get_or_insert(now);
            match read.stream {
                Some(_) if !is_due(Some(gone_at), now, GONE_GRACE_MS) => true,
                Some(stream) => {
                    actions.push(ReadAction::Cancel(stream));
                    false
                }
                None => false,
            }
        });
        actions
    }

    /// The followed streams that ended while their container goes on were cut.
    fn note_closed(&mut self, now: UnixMillis) {
        let pods = self.pods.as_deref().unwrap_or_default();
        for read in &mut self.reads {
            let goes_on = read.state == ReadState::Ended
                && pods
                    .iter()
                    .any(|pod| read.is(pod) && pod.running && pod.restarts == read.restarts);
            if !goes_on {
                read.ended_at = None;
                continue;
            }
            let ended_at = *read.ended_at.get_or_insert(now);
            if is_due(Some(ended_at), now, ENDED_GRACE_MS) {
                read.state = ReadState::Cut(Code::WatchUnreachable, Params::new());
            }
        }
    }

    /// Reads again the containers that ended and started again.
    fn reopen_restarted(&mut self, next_id: NextId<'_>) -> Vec<ReadAction> {
        let pods = self.pods.as_deref().unwrap_or_default();
        self.reads
            .iter_mut()
            .filter(|read| read.stream.is_none() && read.state == ReadState::Ended)
            .filter_map(|read| {
                let pod = pods.iter().find(|pod| read.is(pod))?;
                (pod.running && pod.restarts > read.restarts)
                    .then(|| read.open(Some(pod), LOG_TAIL_LINES, next_id()))
            })
            .collect()
    }

    /// Reads the Pods not read yet, while there is a place.
    fn open_new(&mut self, next_id: NextId<'_>) -> Vec<ReadAction> {
        let pods = self.pods.as_deref().unwrap_or_default();
        let held = self
            .reads
            .iter()
            .filter(|read| {
                read.stream.is_some() || pods.iter().any(|pod| read.is(pod) && !pod.finished)
            })
            .count();
        let mut places = MAX_LOG_STREAMS.saturating_sub(held);
        let mut first_places = MAX_LOG_STREAMS.saturating_sub(self.reads.len());
        let mut new: Vec<&LogSource> = Vec::new();
        for pod in pods {
            let read = self.reads.iter().any(|read| read.is(pod));
            if places == 0 || read || !pod.started || (pod.finished && first_places == 0) {
                continue;
            }
            places -= 1;
            first_places = first_places.saturating_sub(1);
            new.push(pod);
        }
        let most = usize::try_from(LOG_TAIL_LINES).unwrap_or(MIN_TAIL_LINES);
        let tail = (FIRST_LINES / new.len().max(1)).clamp(MIN_TAIL_LINES, most);
        let tail = u32::try_from(tail).unwrap_or(LOG_TAIL_LINES);
        let mut actions = Vec::new();
        for pod in new {
            let mut read = PodRead {
                pod: pod.pod.clone(),
                uid: pod.uid,
                stream: None,
                resume: None,
                restarts: pod.restarts,
                state: ReadState::Connecting,
                ended_at: None,
                gone_at: None,
            };
            actions.push(read.open(Some(pod), tail, next_id()));
            self.reads.push(read);
        }
        actions
    }

    /// Stops reading: "Pause".
    pub(super) fn pause(&mut self) -> Vec<ReadAction> {
        if self.stop.is_some() {
            return Vec::new();
        }
        self.stop = Some(Stop::Paused);
        self.hold()
    }

    /// Closes every stream, to be opened again by [`PodReads::resume`].
    fn hold(&mut self) -> Vec<ReadAction> {
        self.reads
            .iter_mut()
            .filter_map(|read| {
                let stream = read.stream.take()?;
                read.state = ReadState::Held;
                Some(ReadAction::Cancel(stream))
            })
            .collect()
    }

    /// Reads again what was paused, cut or refused, each Pod after its last line.
    pub(super) fn resume(&mut self, next_id: NextId<'_>) -> Vec<ReadAction> {
        self.stop = None;
        self.since = None;
        let pods = self.pods.as_deref().unwrap_or_default();
        self.reads
            .iter_mut()
            .filter(|read| read.stream.is_none())
            .filter_map(|read| {
                let pod = pods.iter().find(|pod| read.is(pod));
                let again = match &read.state {
                    ReadState::Held | ReadState::Cut(..) | ReadState::Failed(..) => true,
                    ReadState::Ended => pod.is_some_and(|pod| pod.running),
                    ReadState::Connecting | ReadState::Waiting(_) | ReadState::Streaming => false,
                };
                again.then(|| read.open(pod, LOG_TAIL_LINES, next_id()))
            })
            .collect()
    }

    /// The streams in flight, closed: the session ends.
    pub(super) fn cancel(&mut self) -> Vec<ReadAction> {
        self.hold()
    }

    /// The Pod a stream reads, with its resume point, for the lines it gave.
    pub(super) fn reading(&mut self, stream: u64) -> Option<(&str, &mut Option<ResumePoint>)> {
        self.reads
            .iter_mut()
            .find(|read| read.stream == Some(stream))
            .map(|read| (read.pod.as_str(), &mut read.resume))
    }

    /// Takes the news of a stream, its lines aside; returns the streams to close (a
    /// refusal of the whole session).
    pub(super) fn news(&mut self, stream: u64, update: StreamUpdate) -> Vec<ReadAction> {
        // Whether one Pod was read already: a refusal is then that of one Pod.
        let any_read = self.reads.iter().any(|read| {
            read.resume.is_some() || matches!(read.state, ReadState::Streaming | ReadState::Ended)
        });
        let Some(read) = self
            .reads
            .iter_mut()
            .find(|read| read.stream == Some(stream))
        else {
            return Vec::new();
        };
        read.state = match update {
            StreamUpdate::Lines(_) => return Vec::new(),
            StreamUpdate::Streaming => ReadState::Streaming,
            StreamUpdate::Waiting { reason } => ReadState::Waiting(reason),
            StreamUpdate::Ended => ReadState::Ended,
            StreamUpdate::Cut { code, params } => ReadState::Cut(code, params),
            StreamUpdate::Failed { code, params } => {
                let everywhere = matches!(code, Code::RbacForbidden | Code::DetailOffline);
                if everywhere && !any_read {
                    self.stop = Some(Stop::Failed(code, params.clone()));
                }
                ReadState::Failed(code, params)
            }
        };
        if !matches!(read.state, ReadState::Streaming | ReadState::Waiting(_)) {
            read.stream = None;
        }
        if self.stop.is_some() {
            self.hold()
        } else {
            Vec::new()
        }
    }

    /// The state of the session: the best of its Pods. `last_at` is the time of its last
    /// line.
    pub(super) fn state(&self, last_at: Option<UnixMillis>) -> LogState {
        match &self.stop {
            Some(Stop::Paused) => return LogState::Paused { last_at },
            Some(Stop::Failed(code, params)) => {
                return LogState::Failed {
                    code: *code,
                    params: params.clone(),
                };
            }
            None => {}
        }
        let Some(pods) = &self.pods else {
            return LogState::Connecting;
        };
        let has = |state: fn(&ReadState) -> bool| self.reads.iter().any(|read| state(&read.state));
        if has(|state| *state == ReadState::Streaming) {
            return LogState::Streaming;
        }
        if has(|state| *state == ReadState::Connecting) {
            return LogState::Connecting;
        }
        let cut = self.reads.iter().find_map(|read| match &read.state {
            ReadState::Cut(code, params) => Some(LogState::Cut {
                at: last_at,
                code: *code,
                params: params.clone(),
            }),
            _ => None,
        });
        if let Some(cut) = cut {
            return cut;
        }
        let waiting = self
            .reads
            .iter()
            .find_map(|read| match &read.state {
                ReadState::Waiting(reason) => Some(reason.clone()),
                _ => None,
            })
            .or_else(|| {
                pods.iter()
                    .find(|pod| !pod.started)
                    .map(|pod| pod.waiting.clone())
            });
        if let Some(reason) = waiting {
            return LogState::WaitingToStart { reason };
        }
        if has(|state| matches!(state, ReadState::Ended | ReadState::Held)) {
            return LogState::Ended;
        }
        self.reads
            .iter()
            .find_map(|read| match &read.state {
                ReadState::Failed(code, params) => Some(LogState::Failed {
                    code: *code,
                    params: params.clone(),
                }),
                _ => None,
            })
            .unwrap_or(LogState::NoPod)
    }

    /// How the Pods are read; `None` until they are listed.
    pub(super) fn counts(&self) -> Option<LogPods> {
        let pods = self.pods.as_ref()?;
        let mut counts = LogPods {
            total: u32::try_from(pods.len()).unwrap_or(u32::MAX),
            change: self.change.clone(),
            ..LogPods::default()
        };
        for pod in pods {
            let count = match self.reads.iter().find(|read| read.is(pod)) {
                None if pod.started => &mut counts.over_limit,
                None => &mut counts.waiting,
                Some(read) => match read.state {
                    ReadState::Waiting(_) => &mut counts.waiting,
                    ReadState::Cut(..) => &mut counts.cut,
                    ReadState::Failed(..) => &mut counts.unreadable,
                    ReadState::Connecting
                    | ReadState::Streaming
                    | ReadState::Held
                    | ReadState::Ended => &mut counts.read,
                },
            };
            *count += 1;
        }
        Some(counts)
    }
}

impl PodRead {
    fn is(&self, pod: &LogSource) -> bool {
        self.uid == pod.uid && self.pod == pod.pod
    }

    /// Opens a stream, after the last line received if any.
    fn open(&mut self, pod: Option<&LogSource>, tail: u32, stream: u64) -> ReadAction {
        self.stream = Some(stream);
        self.state = ReadState::Connecting;
        self.ended_at = None;
        if let Some(pod) = pod {
            self.restarts = pod.restarts;
        }
        ReadAction::Open {
            stream,
            pod: self.pod.clone(),
            start: match self.resume {
                Some(point) => LogStart::Since {
                    at_nanos: point.at_nanos,
                },
                None => LogStart::Tail(tail),
            },
            resume: self.resume,
        }
    }
}

/// Whether both are the same Pod: a StatefulSet gives the name of a Pod to the next one.
fn same_pod(a: &LogSource, b: &LogSource) -> bool {
    a.uid == b.uid && a.pod == b.pod
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: Run = Run {
        previous: false,
        follow: true,
    };

    /// A running Pod; `number` makes its uid.
    fn pod(name: &str, number: u8) -> LogSource {
        LogSource {
            pod: name.to_string(),
            uid: Uid([number; 16]),
            finished: false,
            started: true,
            waiting: None,
            running: true,
            restarts: 0,
            has_previous: false,
        }
    }

    /// A session with the numbers of its streams.
    #[derive(Default)]
    struct Session {
        reads: PodReads,
        last: u64,
    }

    impl Session {
        fn sync(&mut self, pods: &[LogSource], now: UnixMillis) -> Vec<ReadAction> {
            self.sync_run(pods, RUN, now)
        }

        fn sync_run(&mut self, pods: &[LogSource], run: Run, now: UnixMillis) -> Vec<ReadAction> {
            let last = &mut self.last;
            let pods = PodsNow::Listed(pods.to_vec());
            self.reads.sync(pods, run, now, &mut || {
                *last += 1;
                *last
            })
        }

        fn resume(&mut self) -> Vec<ReadAction> {
            let last = &mut self.last;
            self.reads.resume(&mut || {
                *last += 1;
                *last
            })
        }

        fn counts(&self) -> LogPods {
            self.reads.counts().expect("listed")
        }
    }

    /// The Pods opened, with their stream.
    fn opened(actions: &[ReadAction]) -> Vec<(String, u64)> {
        actions
            .iter()
            .filter_map(|action| match action {
                ReadAction::Open { pod, stream, .. } => Some((pod.clone(), *stream)),
                ReadAction::Cancel(_) => None,
            })
            .collect()
    }

    fn failed(code: Code) -> StreamUpdate {
        StreamUpdate::Failed {
            code,
            params: Params::new(),
        }
    }

    #[test]
    fn at_most_twenty_pods_are_read_and_the_others_are_counted() {
        let mut session = Session::default();
        let mut pods: Vec<LogSource> = (0..25u8).map(|n| pod(&format!("api-{n}"), n)).collect();
        let actions = session.sync(&pods, 0);
        assert_eq!(opened(&actions).len(), MAX_LOG_STREAMS);
        // The first answers share what the host holds for the UI.
        assert!(matches!(
            &actions[0],
            ReadAction::Open {
                start: LogStart::Tail(250),
                ..
            }
        ));
        let counts = session.counts();
        assert_eq!((counts.total, counts.read, counts.over_limit), (25, 20, 5));
        // A Pod that finishes gives its place to one that runs, and stays read.
        pods[0].finished = true;
        pods[0].running = false;
        assert!(session.sync(&pods, 100).is_empty(), "its stream is open");
        session.reads.news(1, StreamUpdate::Ended);
        assert_eq!(
            opened(&session.sync(&pods, 200)),
            [("api-20".to_string(), 21)]
        );
        assert_eq!(session.counts().read, 21);
    }

    #[test]
    fn a_job_with_many_finished_pods_does_not_read_them_all() {
        let mut session = Session::default();
        let pods: Vec<LogSource> = (0..60u8)
            .map(|n| LogSource {
                finished: true,
                running: false,
                ..pod(&format!("load-{n}"), n)
            })
            .collect();
        assert_eq!(opened(&session.sync(&pods, 0)).len(), MAX_LOG_STREAMS);
        for stream in 1..=20 {
            session.reads.news(stream, StreamUpdate::Streaming);
            session.reads.news(stream, StreamUpdate::Ended);
        }
        assert!(session.sync(&pods, 300).is_empty());
        assert_eq!(session.reads.state(None), LogState::Ended);
        assert_eq!(session.counts().over_limit, 40);
    }

    #[test]
    fn a_rollout_joins_the_new_pods_and_lets_the_old_ones_finish() {
        let mut session = Session::default();
        let old = pod("api-old", 1);
        let mut new = LogSource {
            started: false,
            running: false,
            waiting: Some("ContainerCreating".to_string()),
            ..pod("api-new", 2)
        };
        session.sync(std::slice::from_ref(&old), 0);
        session.reads.news(1, StreamUpdate::Streaming);
        assert_eq!(session.counts().change, None, "the first list is no change");
        // Not started: nothing is asked of the cluster.
        assert!(session.sync(&[new.clone(), old.clone()], 1_000).is_empty());
        let counts = session.counts();
        assert_eq!((counts.total, counts.read, counts.waiting), (2, 1, 1));
        assert_eq!(session.reads.state(None), LogState::Streaming);
        new.started = true;
        new.running = true;
        assert_eq!(
            opened(&session.sync(&[new.clone(), old], 2_000)),
            [("api-new".to_string(), 2)]
        );
        // The old one goes: its last lines still come, then its stream is closed.
        assert!(session.sync(std::slice::from_ref(&new), 3_000).is_empty());
        assert!(session.reads.reading(1).is_some());
        let closed = session.sync(std::slice::from_ref(&new), 3_000 + GONE_GRACE_MS);
        assert_eq!(closed, [ReadAction::Cancel(1)]);
        assert!(session.reads.reading(1).is_none());
        let change = session.counts().change.expect("told together");
        assert_eq!(change.joined, ["api-new"]);
        assert_eq!(change.left, ["api-old"]);
        assert_eq!(change.at, 3_000);
        // No Pod at all: said as such, and the next one is read.
        session.sync(&[], 100_000);
        session.sync(&[], 100_000 + GONE_GRACE_MS);
        assert_eq!(session.reads.state(None), LogState::NoPod);
        assert_eq!(
            opened(&session.sync(&[pod("api-back", 3)], 200_000)).len(),
            1
        );
    }

    /// The clock is set back by an hour while something is waited for.
    #[test]
    fn a_clock_set_back_does_not_stretch_the_waits() {
        const HOUR: i64 = 3_600_000;
        let mut session = Session::default();
        let (cut, gone) = (pod("api-cut", 1), pod("api-gone", 2));
        session.sync(&[cut.clone(), gone], HOUR);
        session.reads.news(1, StreamUpdate::Streaming);
        session.reads.news(1, StreamUpdate::Ended);
        session.reads.news(2, StreamUpdate::Streaming);
        assert!(session.sync(std::slice::from_ref(&cut), HOUR).is_empty());
        let closed = session.sync(std::slice::from_ref(&cut), 0);
        assert_eq!(closed, [ReadAction::Cancel(2)]);
        assert!(matches!(session.reads.state(None), LogState::Cut { .. }));

        let mut unknown = PodReads::default();
        unknown.sync(PodsNow::Unknown, RUN, HOUR, &mut || 1);
        unknown.sync(PodsNow::Unknown, RUN, 0, &mut || 1);
        assert!(matches!(unknown.state(None), LogState::Failed { .. }));
    }

    #[test]
    fn a_container_that_starts_again_is_read_after_its_last_line() {
        let mut session = Session::default();
        let mut db = pod("db-0", 1);
        session.sync(std::slice::from_ref(&db), 0);
        let point = ResumePoint {
            at_nanos: 7,
            lines_at_that_time: 1,
        };
        *session.reads.reading(1).expect("a stream").1 = Some(point);
        session.reads.news(1, StreamUpdate::Ended);
        db.running = false;
        assert!(session.sync(std::slice::from_ref(&db), 100).is_empty());
        db.running = true;
        db.restarts = 1;
        let again = session.sync(std::slice::from_ref(&db), 200);
        assert!(matches!(
            again.as_slice(),
            [ReadAction::Open {
                start: LogStart::Since { at_nanos: 7 },
                resume: Some(_),
                ..
            }]
        ));
        // A stream closed while the container goes on is a cut, told after a moment.
        session.reads.news(2, StreamUpdate::Ended);
        session.sync(std::slice::from_ref(&db), 300);
        assert_eq!(session.reads.state(None), LogState::Ended);
        session.sync(std::slice::from_ref(&db), 300 + ENDED_GRACE_MS);
        assert!(matches!(
            session.reads.state(Some(5)),
            LogState::Cut { at: Some(5), .. }
        ));
        assert_eq!(session.resume().len(), 1);
        // The same name with another uid is another Pod.
        db.uid = Uid([9; 16]);
        assert_eq!(opened(&session.sync(&[db], 20_000)).len(), 1);
    }

    #[test]
    fn a_first_refusal_stops_everything_and_a_later_one_is_that_of_a_pod() {
        let pods = [pod("api-a", 1), pod("api-b", 2)];
        let mut session = Session::default();
        session.sync(&pods, 0);
        let closed = session.reads.news(1, failed(Code::RbacForbidden));
        assert_eq!(closed, [ReadAction::Cancel(2)]);
        assert!(matches!(
            session.reads.state(None),
            LogState::Failed {
                code: Code::RbacForbidden,
                ..
            }
        ));
        assert!(session.sync(&pods, 1_000).is_empty(), "asked once");
        // The user asks again: this time one Pod answers.
        assert_eq!(opened(&session.resume()).len(), 2);
        session.reads.news(3, StreamUpdate::Streaming);
        assert!(
            session
                .reads
                .news(4, failed(Code::DetailNotFound))
                .is_empty()
        );
        assert_eq!(session.reads.state(None), LogState::Streaming);
        assert_eq!(session.counts().unreadable, 1);
    }

    #[test]
    fn pause_closes_the_streams_and_resume_opens_them_again() {
        let pods = [pod("api-a", 1), pod("api-b", 2)];
        let mut session = Session::default();
        session.sync(&pods, 0);
        session.reads.news(1, StreamUpdate::Streaming);
        assert_eq!(
            session.reads.pause(),
            [ReadAction::Cancel(1), ReadAction::Cancel(2)]
        );
        assert_eq!(
            session.reads.state(Some(3)),
            LogState::Paused { last_at: Some(3) }
        );
        assert!(session.sync(&pods, 500).is_empty());
        assert_eq!(opened(&session.resume()).len(), 2);
        // Every stream cut (the connection was lost): the user resumes.
        for stream in [3, 4] {
            let cut = StreamUpdate::Cut {
                code: Code::WatchUnreachable,
                params: Params::new(),
            };
            session.reads.news(stream, cut);
        }
        assert!(session.sync(&pods, 900).is_empty());
        assert_eq!(session.counts().cut, 2);
        assert_eq!(opened(&session.resume()).len(), 2);
    }

    #[test]
    fn the_previous_run_is_read_for_the_pods_that_have_one() {
        let run = Run {
            previous: true,
            follow: false,
        };
        let restarted = LogSource {
            has_previous: true,
            restarts: 3,
            ..pod("api-a", 1)
        };
        let mut session = Session::default();
        let pods = [restarted, pod("api-b", 2)];
        assert_eq!(
            opened(&session.sync_run(&pods, run, 0)),
            [("api-a".to_string(), 1)]
        );
        assert_eq!(session.counts().total, 1);
        let mut none = Session::default();
        none.sync_run(&pods[1..], run, 0);
        assert!(matches!(
            none.reads.state(None),
            LogState::Failed {
                code: Code::LogsNoPreviousContainer,
                ..
            }
        ));
    }

    #[test]
    fn pods_that_cannot_be_listed_are_said_so() {
        let mut offline = PodReads::default();
        let unreadable = PodsNow::Unreadable {
            code: Code::DetailOffline,
            params: Params::new(),
        };
        offline.sync(unreadable, RUN, 0, &mut || 1);
        assert!(matches!(
            offline.state(None),
            LogState::Failed {
                code: Code::DetailOffline,
                ..
            }
        ));
        let mut unknown = PodReads::default();
        unknown.sync(PodsNow::Unknown, RUN, 0, &mut || 1);
        assert_eq!(unknown.state(None), LogState::Connecting);
        unknown.sync(PodsNow::Unknown, RUN, UNKNOWN_PODS_MS, &mut || 1);
        assert!(matches!(
            unknown.state(None),
            LogState::Failed {
                code: Code::ReadFailed,
                ..
            }
        ));
    }
}
