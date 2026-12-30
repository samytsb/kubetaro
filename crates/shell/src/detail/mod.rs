//! The host side of the detail view: the YAML request and the log session. Private: it
//! names kd-core types.
//!
//! The live host owns one [`DetailHost`] on its engine thread. It turns the detail and
//! log commands of the UI into [`DetailAction`]s for its source (the I/O thread), takes
//! back what the source read as [`DetailInput`]s, and sends the events to the UI
//! through its own [`outbox::DetailOutbox`]: the log lines not yet delivered wait in a
//! [`kd_api::detail::LogRing`] of 10 000 lines and 16 MB, the oldest dropped first.
//!
//! The summary of the detail (`DetailUpdated`) is not here: the engine builds it from
//! its state.
//!
//! Rules:
//! - one YAML request and one log session at a time; a new one cancels the previous;
//! - `OpenDetail` of another object, `CloseDetail` and the end of the host cancel both;
//! - a session on a workload reads one stream per Pod ([`workload_logs`]): the engine
//!   thread gives it the Pods of now ([`DetailHost::sync_pods`]);
//! - `PauseLogs` closes the stream and keeps the session; `ResumeLogs` opens it again
//!   from the last line received (`sinceTime`, duplicates dropped by the source);
//! - answers of a cancelled request or stream are ignored (each has its own number);
//! - the YAML of a Secret whose full GET was refused (403) is the metadata the host
//!   already holds ([`held_secret`]), never a second GET;
//! - the object of the last YAML answered (its [`EditBase`]: what an edit of the tab is
//!   compared with) stays here, on the engine thread, never in an event, the store or a
//!   log; a new YAML request, `OpenDetail` of another object, `CloseDetail` and the end
//!   of the host drop it.

pub(crate) mod held_secret;
mod outbox;
mod workload_logs;

use kd_api::detail::{LOG_TAIL_LINES, LogLine, LogPods, LogState, LogTarget, reads_pod_logs};
use kd_api::{Code, Command, Event, Generation, Kind, ObjectKey, Params, UnixMillis, YamlText};
use kd_core::edit::EditBase;
use kd_core::pod_logs::{LogStart, RawLogLine, ResumePoint};
use kd_core::table::CommandOutcome;

use self::outbox::DetailOutbox;
pub(crate) use self::outbox::EventSink;
pub(crate) use self::workload_logs::PodsNow;
use self::workload_logs::{PodReads, ReadAction, Run};

/// What a source must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DetailAction {
    /// Read the YAML of `key`; answer with [`DetailInput::Yaml`] and the same `request`.
    FetchYaml {
        /// Number of the request.
        request: u64,
        /// The object.
        key: ObjectKey,
    },
    /// Forget the YAML request in flight.
    CancelYaml,
    /// Open a log stream; answer with [`DetailInput::Stream`] and the same number.
    OpenStream(StreamRequest),
    /// Close a log stream in flight.
    CancelStream {
        /// Its number.
        stream: u64,
    },
}

/// One log stream to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamRequest {
    /// Number of the stream (several per session: one per open or resume, and one per
    /// Pod of a workload).
    pub(crate) stream: u64,
    /// The container of a Pod (never a workload).
    pub(crate) target: LogTarget,
    /// Keep the stream open for new lines.
    pub(crate) follow: bool,
    /// Where it starts.
    pub(crate) start: LogStart,
    /// The lines already received, to drop from a resumed stream.
    pub(crate) resume: Option<ResumePoint>,
}

/// What a source read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DetailInput {
    /// The answer of a YAML request.
    Yaml {
        /// Number of the request.
        request: u64,
        /// The object.
        key: ObjectKey,
        /// The text or the failure.
        outcome: YamlOutcome,
    },
    /// News of a log stream.
    Stream {
        /// Number of the stream.
        stream: u64,
        /// What happened.
        update: StreamUpdate,
    },
}

/// The answer of a YAML request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum YamlOutcome {
    /// The text.
    Ready {
        /// The YAML.
        text: YamlText,
        /// The metadata of a Secret whose full GET was refused (403), no data.
        metadata_only: bool,
        /// The object the text shows, as it was read: kept by the host for an edit of
        /// the tab (`None` for the metadata of a Secret: it cannot be edited).
        base: Option<EditBase>,
    },
    /// The full GET of a Secret was refused (403). The engine thread answers with the
    /// metadata the host already holds ([`held_secret::fallback`]): a second GET would
    /// be refused by the same RBAC rule (`get secrets`), whatever its `Accept`.
    SecretForbidden,
    /// The failure.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

/// News of a log stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamUpdate {
    /// The container has not started; the source asks again later.
    Waiting {
        /// The waiting reason, if known.
        reason: Option<String>,
    },
    /// The stream is open.
    Streaming,
    /// New lines (already without duplicates on a resume).
    Lines(Vec<RawLogLine>),
    /// The stream ended (the container stopped, or a stream without follow is done).
    Ended,
    /// The stream was cut: "Reprendre".
    Cut {
        /// What cut it.
        code: Code,
        /// What the cluster answered, when it did.
        params: Params,
    },
    /// The logs cannot be read.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

/// The log session of the UI.
#[derive(Debug, Clone)]
struct LogSession {
    id: u64,
    target: LogTarget,
    follow: bool,
    /// The stream in flight, `None` when paused, cut, ended or failed.
    stream: Option<u64>,
    /// The last line received, for a resume.
    resume: Option<ResumePoint>,
    /// Time of the last line received (with a timestamp).
    last_at: Option<UnixMillis>,
    /// Number of the last line given to the UI.
    last_seq: u64,
    state: LogState,
    /// The Pods read, in a session on a workload (`stream` and `resume` are then unused:
    /// each Pod has its own).
    pods: Option<PodReads>,
    /// How they are read, as last told to the UI.
    told: Option<LogPods>,
}

/// The YAML request and the log session of one host.
#[derive(Debug)]
pub(crate) struct DetailHost {
    open: Option<ObjectKey>,
    yaml_request: Option<u64>,
    /// The object of the last YAML answered, for an edit of its tab.
    edit_base: Option<(ObjectKey, EditBase)>,
    session: Option<LogSession>,
    /// What the news of a stream asked for, until [`DetailHost::take_actions`].
    pending: Vec<DetailAction>,
    last_id: u64,
    outbox: DetailOutbox,
}

impl Default for DetailHost {
    fn default() -> Self {
        DetailHost::new()
    }
}

/// Whether a command is about the detail view or the logs.
pub(crate) fn is_detail_command(command: &Command) -> bool {
    matches!(
        command,
        Command::OpenDetail { .. }
            | Command::CloseDetail
            | Command::RequestYaml { .. }
            | Command::StartLogs { .. }
            | Command::PauseLogs
            | Command::ResumeLogs
            | Command::StopLogs
    )
}

/// Whether a command only stops something (`CloseDetail`, `StopLogs`, `PauseLogs`):
/// such a command is handled whatever its generation, since stopping is always safe
/// (one sent just before an engine rebuild must still stop the YAML request and the
/// log stream).
pub(crate) fn is_detail_stop_command(command: &Command) -> bool {
    matches!(
        command,
        Command::CloseDetail | Command::StopLogs | Command::PauseLogs
    )
}

/// Whether the detail host handles `command`, given what the engine answered: a detail
/// command the engine did not find stale, or a stop command whatever its generation.
pub(crate) fn detail_host_handles(command: &Command, outcome: CommandOutcome) -> bool {
    is_detail_command(command)
        && (outcome != CommandOutcome::Stale || is_detail_stop_command(command))
}

impl LogSession {
    /// What the source does for the Pods of a workload.
    fn actions_of(&self, actions: Vec<ReadAction>) -> Vec<DetailAction> {
        actions
            .into_iter()
            .map(|action| match action {
                ReadAction::Cancel(stream) => DetailAction::CancelStream { stream },
                ReadAction::Open {
                    stream,
                    pod,
                    start,
                    resume,
                } => DetailAction::OpenStream(StreamRequest {
                    stream,
                    target: LogTarget {
                        object: ObjectKey {
                            kind: Kind::Pod,
                            namespace: self.target.object.namespace.clone(),
                            name: pod,
                        },
                        container: self.target.container.clone(),
                        previous: self.target.previous,
                    },
                    follow: self.follow,
                    start,
                    resume,
                }),
            })
            .collect()
    }
}

impl DetailHost {
    /// No detail open.
    pub(crate) fn new() -> Self {
        DetailHost {
            open: None,
            yaml_request: None,
            edit_base: None,
            session: None,
            pending: Vec::new(),
            last_id: 0,
            outbox: DetailOutbox::new(),
        }
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// The object of the open detail.
    pub(crate) fn open_key(&self) -> Option<&ObjectKey> {
        self.open.as_ref()
    }

    /// The object the last YAML tab of `key` showed, as it was read: what an edit of
    /// that tab is compared with.
    pub(crate) fn edit_base(&self, key: &ObjectKey) -> Option<&EditBase> {
        self.edit_base
            .as_ref()
            .filter(|(held, _)| held == key)
            .map(|(_, base)| base)
    }

    /// Handles a detail or log command (its generation already checked, see
    /// [`detail_host_handles`]); returns what the source must do, in order.
    pub(crate) fn handle(&mut self, command: &Command) -> Vec<DetailAction> {
        match command {
            Command::OpenDetail { key } => {
                if self.open.as_ref() == Some(key) {
                    return Vec::new();
                }
                let actions = self.cancel_all();
                self.open = Some(key.clone());
                actions
            }
            Command::CloseDetail => {
                let actions = self.cancel_all();
                self.open = None;
                actions
            }
            Command::RequestYaml { key } => self.request_yaml(key),
            Command::StartLogs {
                object,
                container,
                previous,
                follow,
            } => {
                let target = LogTarget {
                    object: object.clone(),
                    container: container.clone(),
                    previous: *previous,
                };
                self.start_logs(target, *follow)
            }
            Command::PauseLogs => self.pause_logs(),
            Command::ResumeLogs => self.resume_logs(),
            Command::StopLogs => {
                let actions = self.cancel_stream();
                self.session = None;
                self.outbox.end_session();
                actions
            }
            _ => Vec::new(),
        }
    }

    /// Stops everything (the host stops, the I/O side lost its session): nothing more
    /// is asked of the source.
    pub(crate) fn cancel_all(&mut self) -> Vec<DetailAction> {
        let mut actions = Vec::new();
        self.edit_base = None;
        if self.yaml_request.take().is_some() {
            actions.push(DetailAction::CancelYaml);
        }
        actions.extend(self.cancel_stream());
        self.session = None;
        self.outbox.clear();
        actions
    }

    fn cancel_stream(&mut self) -> Vec<DetailAction> {
        // What the news asked for is about the streams closed here.
        let mut actions = std::mem::take(&mut self.pending);
        let Some(session) = self.session.as_mut() else {
            return actions;
        };
        if let Some(pods) = &mut session.pods {
            let cancelled = pods.cancel();
            actions.extend(session.actions_of(cancelled));
        } else if let Some(stream) = session.stream.take() {
            actions.push(DetailAction::CancelStream { stream });
        }
        actions
    }

    fn request_yaml(&mut self, key: &ObjectKey) -> Vec<DetailAction> {
        let mut actions = Vec::new();
        if self.yaml_request.is_some() {
            actions.push(DetailAction::CancelYaml);
        }
        let request = self.next_id();
        self.yaml_request = Some(request);
        // A new read: the draft of the old one is never compared with it.
        self.edit_base = None;
        self.outbox.drop_yaml();
        actions.push(DetailAction::FetchYaml {
            request,
            key: key.clone(),
        });
        actions
    }

    fn start_logs(&mut self, target: LogTarget, follow: bool) -> Vec<DetailAction> {
        let mut actions = self.cancel_stream();
        let id = self.next_id();
        // The Pods of a workload come with the first `sync_pods`.
        let workload = reads_pod_logs(target.object.kind);
        let stream = (!workload).then(|| self.next_id());
        self.outbox.start_session(id, target.clone());
        self.session = Some(LogSession {
            id,
            target: target.clone(),
            follow,
            stream,
            resume: None,
            last_at: None,
            last_seq: 0,
            state: LogState::Connecting,
            pods: workload.then(PodReads::default),
            told: None,
        });
        self.queue_state(LogState::Connecting);
        let Some(stream) = stream else {
            return actions;
        };
        actions.push(DetailAction::OpenStream(StreamRequest {
            stream,
            target,
            follow,
            start: LogStart::Tail(LOG_TAIL_LINES),
            resume: None,
        }));
        actions
    }

    /// The workload and the container of the log session, when it reads several Pods.
    pub(crate) fn workload_logs(&self) -> Option<&LogTarget> {
        self.session
            .as_ref()
            .filter(|session| session.pods.is_some())
            .map(|session| &session.target)
    }

    /// Compares the Pods of the workload of the log session with those it reads: opens
    /// the streams of the new ones, closes those of the ones gone.
    pub(crate) fn sync_pods(&mut self, pods: PodsNow, now: UnixMillis) -> Vec<DetailAction> {
        let last_id = &mut self.last_id;
        let Some(session) = self.session.as_mut() else {
            return Vec::new();
        };
        let run = Run {
            previous: session.target.previous,
            follow: session.follow,
        };
        let Some(reads) = &mut session.pods else {
            return Vec::new();
        };
        let actions = reads.sync(pods, run, now, &mut || {
            *last_id += 1;
            *last_id
        });
        let actions = session.actions_of(actions);
        self.tell_pods();
        actions
    }

    /// What the news of the streams asked for since the last call.
    pub(crate) fn take_actions(&mut self) -> Vec<DetailAction> {
        std::mem::take(&mut self.pending)
    }

    /// Tells the UI the state and the counts of a session on a workload, when they
    /// changed.
    fn tell_pods(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Some(reads) = &session.pods else {
            return;
        };
        let state = reads.state(session.last_at);
        let counts = reads.counts();
        if let Some(counts) = counts.filter(|counts| session.told.as_ref() != Some(counts)) {
            session.told = Some(counts.clone());
            self.outbox.push_pods(Event::LogPods {
                session: session.id,
                target: session.target.clone(),
                pods: counts,
            });
        }
        if session.state != state {
            self.queue_state(state);
        }
    }

    fn pause_logs(&mut self) -> Vec<DetailAction> {
        if let Some(session) = self.session.as_mut()
            && let Some(reads) = &mut session.pods
        {
            let actions = reads.pause();
            let actions = session.actions_of(actions);
            self.tell_pods();
            return actions;
        }
        let actions = self.cancel_stream();
        if actions.is_empty() {
            return actions;
        }
        let last_at = self.session.as_ref().and_then(|session| session.last_at);
        self.queue_state(LogState::Paused { last_at });
        actions
    }

    fn resume_logs(&mut self) -> Vec<DetailAction> {
        if let Some(session) = self.session.as_mut()
            && let Some(reads) = &mut session.pods
        {
            let last_id = &mut self.last_id;
            let actions = reads.resume(&mut || {
                *last_id += 1;
                *last_id
            });
            let actions = session.actions_of(actions);
            self.tell_pods();
            return actions;
        }
        let stream = self.next_id();
        let Some(session) = self.session.as_mut() else {
            return Vec::new();
        };
        if session.stream.is_some() {
            return Vec::new();
        }
        session.stream = Some(stream);
        let start = match session.resume {
            Some(point) => LogStart::Since {
                at_nanos: point.at_nanos,
            },
            None => LogStart::Tail(LOG_TAIL_LINES),
        };
        let request = StreamRequest {
            stream,
            target: session.target.clone(),
            follow: session.follow,
            start,
            resume: session.resume,
        };
        self.queue_state(LogState::Connecting);
        vec![DetailAction::OpenStream(request)]
    }

    /// Takes what a source read.
    pub(crate) fn apply(&mut self, input: DetailInput) {
        match input {
            DetailInput::Yaml {
                request,
                key,
                outcome,
            } => {
                if self.yaml_request != Some(request) {
                    return;
                }
                self.yaml_request = None;
                self.edit_base = None;
                let event = match outcome {
                    YamlOutcome::Ready {
                        text,
                        metadata_only,
                        base,
                    } => {
                        if let Some(base) = base.filter(|_| !metadata_only) {
                            self.edit_base = Some((key.clone(), base));
                        }
                        Event::YamlReady {
                            key,
                            text,
                            metadata_only,
                        }
                    }
                    // Not resolved by the engine thread: the key alone.
                    YamlOutcome::SecretForbidden => Event::YamlReady {
                        text: held_secret::metadata_yaml(&key, None),
                        key,
                        metadata_only: true,
                    },
                    YamlOutcome::Failed { code, params } => Event::YamlFailed { key, code, params },
                };
                self.outbox.push_yaml(event);
            }
            DetailInput::Stream { stream, update } => self.apply_stream(stream, update),
        }
    }

    fn apply_stream(&mut self, stream: u64, update: StreamUpdate) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let (pod, resume) = match &mut session.pods {
            None if session.stream == Some(stream) => (None, &mut session.resume),
            None => return,
            Some(reads) => match reads.reading(stream) {
                Some((pod, resume)) => (Some(pod.to_string()), resume),
                None => return,
            },
        };
        if let StreamUpdate::Lines(lines) = update {
            for line in lines {
                ResumePoint::advance(resume, &line);
                let at = line.at_millis();
                // The Pods of a workload do not come in time order.
                session.last_at = match pod {
                    Some(_) => session.last_at.max(at),
                    None => at.or(session.last_at),
                };
                session.last_seq += 1;
                self.outbox.push_line(LogLine {
                    seq: session.last_seq,
                    at,
                    text: line.text,
                    truncated: line.truncated,
                    pod: pod.clone(),
                });
            }
            return;
        }
        if let Some(reads) = &mut session.pods {
            let actions = reads.news(stream, update);
            let actions = session.actions_of(actions);
            self.pending.extend(actions);
            self.tell_pods();
            return;
        }
        let state = match update {
            // Taken above.
            StreamUpdate::Lines(_) => return,
            StreamUpdate::Waiting { reason } => LogState::WaitingToStart { reason },
            StreamUpdate::Streaming => LogState::Streaming,
            StreamUpdate::Ended => {
                session.stream = None;
                LogState::Ended
            }
            StreamUpdate::Cut { code, params } => {
                session.stream = None;
                LogState::Cut {
                    at: session.last_at,
                    code,
                    params,
                }
            }
            StreamUpdate::Failed { code, params } => {
                session.stream = None;
                LogState::Failed { code, params }
            }
        };
        self.queue_state(state);
    }

    /// Queues a state of the session when it differs from the last one.
    fn queue_state(&mut self, state: LogState) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if session.state == state && state != LogState::Connecting {
            return;
        }
        session.state = state.clone();
        let event = Event::LogState {
            session: session.id,
            target: session.target.clone(),
            state,
        };
        self.outbox.push_log_event(event);
    }

    /// The stream in flight, if any (tests).
    #[cfg(test)]
    pub(crate) fn stream(&self) -> Option<u64> {
        self.session.as_ref().and_then(|session| session.stream)
    }

    /// Sends what waits to `sink`, tagged with `generation`, while it has room (log
    /// lines only while it is almost empty, see [`outbox`]). Returns whether anything
    /// was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        self.outbox.flush(generation, sink)
    }
}

#[cfg(test)]
mod tests {
    use kd_api::{EventMessage, Kind};

    use super::*;

    fn pod() -> ObjectKey {
        ObjectKey::namespaced(Kind::Pod, "payments", "api-0")
    }

    fn start(previous: bool) -> Command {
        Command::StartLogs {
            object: pod(),
            container: "app".to_string(),
            previous,
            follow: true,
        }
    }

    fn line(second: i128, text: &str) -> RawLogLine {
        RawLogLine {
            at_nanos: Some(second * 1_000_000_000),
            text: text.to_string(),
            truncated: false,
        }
    }

    /// A channel that the UI reads at once: it never holds an event.
    struct ReadAtOnce(std::cell::RefCell<Vec<Event>>);

    impl EventSink for ReadAtOnce {
        fn waiting(&self) -> usize {
            0
        }

        fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
            self.0.borrow_mut().push(message.body);
            None
        }
    }

    /// Every event the host sends to a channel with room.
    fn sent(host: &mut DetailHost) -> Vec<Event> {
        let sink = ReadAtOnce(std::cell::RefCell::new(Vec::new()));
        host.flush(Generation::default(), &sink);
        sink.0.take()
    }

    fn opened_stream(actions: &[DetailAction]) -> StreamRequest {
        actions
            .iter()
            .find_map(|action| match action {
                DetailAction::OpenStream(request) => Some(request.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no stream opened in {actions:?}"))
    }

    #[test]
    fn a_session_streams_pauses_and_resumes_after_its_last_line() {
        let mut host = DetailHost::new();
        host.handle(&Command::OpenDetail { key: pod() });
        let first = opened_stream(&host.handle(&start(false)));
        assert_eq!(first.start, LogStart::Tail(LOG_TAIL_LINES));
        host.apply(DetailInput::Stream {
            stream: first.stream,
            update: StreamUpdate::Streaming,
        });
        host.apply(DetailInput::Stream {
            stream: first.stream,
            update: StreamUpdate::Lines(vec![line(4, "a"), line(5, "b")]),
        });
        let events = sent(&mut host);
        assert!(matches!(
            &events[0],
            Event::LogState {
                state: LogState::Connecting,
                ..
            }
        ));
        assert!(matches!(
            &events[1],
            Event::LogState {
                state: LogState::Streaming,
                ..
            }
        ));
        let Event::LogLines { lines, dropped, .. } = &events[2] else {
            panic!("lines");
        };
        assert_eq!(*dropped, 0);
        let seqs: Vec<u64> = lines.iter().map(|line| line.seq).collect();
        assert_eq!(seqs, [1, 2]);

        assert_eq!(
            host.handle(&Command::PauseLogs),
            [DetailAction::CancelStream {
                stream: first.stream
            }]
        );
        assert!(matches!(
            sent(&mut host).as_slice(),
            [Event::LogState {
                state: LogState::Paused {
                    last_at: Some(5_000)
                },
                ..
            }]
        ));
        let resumed = opened_stream(&host.handle(&Command::ResumeLogs));
        assert_eq!(
            resumed.start,
            LogStart::Since {
                at_nanos: 5_000_000_000
            }
        );
        assert_eq!(
            resumed.resume,
            Some(ResumePoint {
                at_nanos: 5_000_000_000,
                lines_at_that_time: 1
            })
        );
        // The old stream is cancelled: its news is ignored.
        host.apply(DetailInput::Stream {
            stream: first.stream,
            update: StreamUpdate::Lines(vec![line(9, "old")]),
        });
        host.apply(DetailInput::Stream {
            stream: resumed.stream,
            update: StreamUpdate::Lines(vec![line(6, "c")]),
        });
        let events = sent(&mut host);
        let lines: Vec<(u64, String)> = events
            .iter()
            .filter_map(|event| match event {
                Event::LogLines { lines, .. } => Some(lines.clone()),
                _ => None,
            })
            .flatten()
            .map(|line| (line.seq, line.text))
            .collect();
        assert_eq!(lines, [(3, "c".to_string())]);
    }

    #[test]
    fn a_cut_offers_reprendre_and_close_cancels_everything() {
        let mut host = DetailHost::new();
        host.handle(&Command::OpenDetail { key: pod() });
        let stream = opened_stream(&host.handle(&start(false)));
        host.apply(DetailInput::Stream {
            stream: stream.stream,
            update: StreamUpdate::Lines(vec![line(7, "a")]),
        });
        host.apply(DetailInput::Stream {
            stream: stream.stream,
            update: StreamUpdate::Cut {
                code: Code::WatchUnreachable,
                params: Params::new(),
            },
        });
        let events = sent(&mut host);
        assert!(matches!(
            events.last(),
            Some(Event::LogState {
                state: LogState::Cut {
                    at: Some(7_000),
                    code: Code::WatchUnreachable,
                    ..
                },
                ..
            })
        ));
        assert_eq!(host.stream(), None);
        let resumed = opened_stream(&host.handle(&Command::ResumeLogs));
        let yaml = host.handle(&Command::RequestYaml { key: pod() });
        assert!(matches!(yaml.as_slice(), [DetailAction::FetchYaml { .. }]));
        let actions = host.handle(&Command::CloseDetail);
        assert_eq!(
            actions,
            [
                DetailAction::CancelYaml,
                DetailAction::CancelStream {
                    stream: resumed.stream
                }
            ]
        );
        host.apply(DetailInput::Stream {
            stream: resumed.stream,
            update: StreamUpdate::Lines(vec![line(8, "late")]),
        });
        assert!(sent(&mut host).is_empty(), "nothing after CloseDetail");
    }

    #[test]
    fn yaml_answers_of_an_older_request_are_ignored() {
        let mut host = DetailHost::new();
        let first = host.handle(&Command::RequestYaml { key: pod() });
        let second = host.handle(&Command::RequestYaml { key: pod() });
        let request_of = |actions: &[DetailAction]| {
            actions.iter().find_map(|action| match action {
                DetailAction::FetchYaml { request, .. } => Some(*request),
                _ => None,
            })
        };
        assert_eq!(second.first(), Some(&DetailAction::CancelYaml));
        for (request, text) in [(request_of(&first), "old"), (request_of(&second), "new")] {
            host.apply(DetailInput::Yaml {
                request: request.unwrap_or_default(),
                key: pod(),
                outcome: YamlOutcome::Ready {
                    text: YamlText::new(text.to_string()),
                    metadata_only: false,
                    base: None,
                },
            });
        }
        let events = sent(&mut host);
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], Event::YamlReady { text, .. } if text.as_str() == "new"));
    }

    #[test]
    fn the_object_of_the_last_yaml_stays_for_an_edit_until_the_next_read() {
        let mut host = DetailHost::new();
        let json = r#"{"apiVersion":"v1","kind":"Pod","metadata":{"name":"api-0","namespace":"payments","uid":"u-1","resourceVersion":"7"}}"#;
        let (text, base) = kd_core::yaml::yaml_tab_with_base(Kind::Pod, json).expect("valid JSON");
        let actions = host.handle(&Command::RequestYaml { key: pod() });
        let Some(DetailAction::FetchYaml { request, .. }) = actions.last() else {
            panic!("{actions:?}");
        };
        host.apply(DetailInput::Yaml {
            request: *request,
            key: pod(),
            outcome: YamlOutcome::Ready {
                text,
                metadata_only: false,
                base: Some(base.clone()),
            },
        });
        assert_eq!(host.edit_base(&pod()), Some(&base));
        let other = ObjectKey::namespaced(Kind::Pod, "payments", "api-1");
        assert_eq!(host.edit_base(&other), None, "only for its own object");
        // The YAML event carries the text, never the base.
        assert!(!format!("{:?}", sent(&mut host)).contains("EditBase"));
        // A new read drops it; so does closing the detail.
        host.handle(&Command::RequestYaml { key: pod() });
        assert_eq!(host.edit_base(&pod()), None);
        host.handle(&Command::CloseDetail);
        assert_eq!(host.edit_base(&pod()), None);
    }
}
