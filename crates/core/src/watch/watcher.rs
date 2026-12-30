// Copyright the kube-rs contributors.
// Changes copyright the Kubetaro authors.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
// Adapted from kube-runtime 5.1.0 src/watcher.rs (the `State` machine,
// `step_trampolined`, `step` and `watcher_inner`).
//
// Changes from the original:
// - requests are built with `kube_core::Request` and sent over kd-core's
//   `ApiTransport` instead of `kube::Api`; objects stay raw JSON (`RawObject`) and
//   only `kind`, `uid` and `resourceVersion` are read (`object::ObjectHead`);
// - emits kd-core's `WatchEvent`: `Heartbeat` on a successful resume, `Bookmark`,
//   and coded `Error` events (`WatchFailure`) instead of `watcher::Error`;
// - the initial list announces itself only once its first page arrived, a streaming
//   list is tried first and falls back to a paginated list when refused (by the server,
//   or by the rights of a user who may list but not watch), and LIST
//   requests never carry `resourceVersion` (no `ListSemantic::Any`);
// - an absolute client deadline (timeoutSeconds + margin) per request instead of an
//   idle timeout per item;
// - metadata-only resources check the media type and the `kind` before emitting
//   anything, and stop for good on a mismatch or a 406/415 answer;
// - a LIST page body over the size limit is asked again with half the `limit`;
// - the backoff is built in (no `backon`), with `Retry-After` and slow retries for
//   refusals (a few fast ones after a connection loss); a refusal lists again instead
//   of resuming, unless it refused a watch request before any was accepted from the
//   watcher's own list (that one resumes, and lists again once accepted); LIST pages
//   wait for a `ListScheduler` permit.

//! The watch state machine (see the module documentation of [`super`]).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::{StatusCode, header};
use kd_api::Code;
use serde_json::value::RawValue;
use tokio::time::{Instant, timeout_at};
use tracing::{debug, warn};

use crate::live::{
    ApiResponse, ApiTransport, BodyStream, HasCode, RawObject, ResourceSpec, TransportError,
    WatchEvent, WatchFailure, asked_again, code_for_status, retry_after,
};

use super::backoff::{self, Backoff};
use super::media;
use super::object::{ListHead, ListPage, ObjectHead, StatusHead, WatchLine};
use super::request::{self, BuildError};
use super::scheduler::{ListPermit, ListScheduler};
use super::{MIN_PAGE_SIZE, WatchConfig};

/// A watch request that ended this soon without sending a line counts as a failure for
/// the backoff (a server or proxy that closes every watch at once), not as a healthy
/// end of `timeoutSeconds`.
pub(crate) const MIN_HEALTHY_WATCH: Duration = Duration::from_secs(10);

/// The internal state machine driving the watcher (kube-runtime's `State`).
enum State {
    /// The next step starts the initial list (a streaming list or the first page).
    Empty,
    /// Paginating through the initial LIST.
    InitPage {
        /// `continue` of the last page, `None` before the first page and after the last.
        continue_token: Option<String>,
        /// Items of the last page not emitted yet.
        objects: VecDeque<Box<RawValue>>,
        /// `resourceVersion` of the last page.
        resource_version: Option<String>,
        /// Whether `InitStarted` was emitted (once the first page arrived).
        started: bool,
    },
    /// A streaming list (`sendInitialEvents`) is sending its initial events; the
    /// permit is held until the end-of-initial-events bookmark.
    InitialWatch {
        stream: OpenWatch,
        permit: ListPermit,
    },
    /// The initial list is complete, or a watch ended: start a watch from
    /// `resource_version`.
    InitListed {
        resource_version: String,
        /// Whether a watch already ran from this list: a successful start is then a
        /// resume, and emits `Heartbeat`.
        resumed: bool,
    },
    /// A watch is streaming events.
    Watching {
        resource_version: String,
        stream: OpenWatch,
    },
    /// Stopped for good after a permanent failure; the stream ends.
    Stopped,
}

/// The body of a watch request in progress.
struct OpenWatch {
    body: BodyStream,
    /// The client deadline of the request (timeoutSeconds + margin).
    deadline: Instant,
    /// When the response headers arrived.
    opened_at: Instant,
    /// Whether at least one line arrived.
    saw_line: bool,
}

impl OpenWatch {
    fn new(response: ApiResponse, deadline: Instant) -> Self {
        OpenWatch {
            body: response.into_body(),
            deadline,
            opened_at: Instant::now(),
            saw_line: false,
        }
    }
}

/// What reading one line of a watch gave.
enum Line {
    Data(Bytes),
    End,
    Failed(TransportError),
    Deadline,
}

/// Why a step failed. Turned into a [`WatchFailure`] by [`Watcher::fail`].
#[derive(Debug)]
enum Failure {
    /// A non-success HTTP status, or the `code` of an `ERROR` event.
    Status {
        status: u16,
        retry_after: Option<Duration>,
    },
    /// Below HTTP.
    Transport(TransportError),
    /// The client deadline (timeoutSeconds + margin) passed without an answer.
    Deadline,
    /// A body or a line that is not the expected JSON, or a request that could not be
    /// built.
    Invalid,
    /// An object or a list without `resourceVersion`.
    NoResourceVersion,
    /// A metadata-only resource answered in another form, or refused the metadata
    /// media type with 406 or 415: permanent.
    MetadataUnsupported {
        /// The HTTP status, when the refusal was one.
        http_status: Option<u16>,
    },
}

impl Failure {
    /// A metadata form refused by the body (not by an HTTP status).
    const METADATA_BODY: Failure = Failure::MetadataUnsupported { http_status: None };
}

impl From<BuildError> for Failure {
    fn from(_: BuildError) -> Self {
        Failure::Invalid
    }
}

/// One parsed watch line, owning what it keeps.
enum ParsedLine {
    Added(RawObject, ObjectHead),
    Modified(RawObject, ObjectHead),
    Deleted(RawObject, ObjectHead),
    Bookmark(ObjectHead),
    Error(Option<u16>),
    Unknown,
}

/// Reads one watch line. The object is copied only for the event types that emit it.
fn parse_line(line: &[u8]) -> Result<ParsedLine, serde_json::Error> {
    let line = WatchLine::parse(line)?;
    let object = line.object.get().as_bytes();
    let parsed = match line.event_type.as_str() {
        "ADDED" => ParsedLine::Added(owned(line.object), ObjectHead::parse(object)?),
        "MODIFIED" => ParsedLine::Modified(owned(line.object), ObjectHead::parse(object)?),
        "DELETED" => ParsedLine::Deleted(owned(line.object), ObjectHead::parse(object)?),
        "BOOKMARK" => ParsedLine::Bookmark(ObjectHead::parse(object)?),
        "ERROR" => ParsedLine::Error(StatusHead::parse(object)?.code),
        _ => ParsedLine::Unknown,
    };
    Ok(parsed)
}

/// Copies a borrowed raw object out of its line.
fn owned(object: &RawValue) -> RawObject {
    RawObject::new(object.to_owned())
}

/// The `Content-Type` of a response, empty when absent or not text.
fn content_type(response: &ApiResponse) -> String {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

/// The wall clock, for `Retry-After` given as an HTTP date.
fn now_millis() -> kd_api::UnixMillis {
    jiff::Timestamp::now().as_millisecond()
}

/// The watcher of one resource in one scope.
pub(crate) struct Watcher {
    transport: Arc<dyn ApiTransport>,
    scheduler: Arc<ListScheduler>,
    resource: ResourceSpec,
    /// The collection path (`/api/v1/namespaces/{ns}/pods`).
    collection: String,
    config: WatchConfig,
    backoff: Backoff,
    /// `limit` of the next LIST page: [`WatchConfig::page_size`], halved after a page
    /// body over [`WatchConfig::max_page_bytes`]; reset when a new list starts.
    page_limit: u32,
    /// Slept before the next step (set with each `Error` event).
    pending_delay: Option<Duration>,
    /// Fast tries left for a refusal that follows a connection loss: none before a
    /// watch request is accepted, all of them again each time one is.
    fast_refusals: u32,
    /// A connection loss (transport failure, deadline, 5xx) came since a watch request
    /// was last accepted.
    disrupted: bool,
    /// A refusal came since a watch request was last accepted (a list alone does not
    /// count): the next ones log at debug only.
    refused: bool,
    /// The watcher's own list completed and no watch request was accepted since: a
    /// refusal then refuses the watch, not the list (see `watch_refused`), even after
    /// other failures of the watch request.
    list_unwatched: bool,
    /// A watch request was refused before any was accepted from this watcher's own list
    /// (a user who may list but not watch): the retries resume from that list instead
    /// of listing again, and the first one accepted lists again, so that the scope
    /// shows it is live.
    watch_refused: bool,
    state: State,
}

impl Watcher {
    /// A watcher in the `Empty` state; the first step waits `start_delay`.
    pub(crate) fn new(
        transport: Arc<dyn ApiTransport>,
        scheduler: Arc<ListScheduler>,
        resource: ResourceSpec,
        collection: String,
        config: WatchConfig,
        start_delay: Option<Duration>,
    ) -> Self {
        Watcher {
            transport,
            scheduler,
            resource,
            collection,
            page_limit: config.page_size,
            config,
            backoff: Backoff::default(),
            pending_delay: start_delay,
            fast_refusals: 0,
            disrupted: false,
            refused: false,
            list_unwatched: false,
            watch_refused: false,
            state: State::Empty,
        }
    }

    /// A watch request was accepted (a streaming list is one): the server answers and
    /// lets the watch read again.
    fn note_accepted(&mut self) {
        self.fast_refusals = backoff::FAST_REFUSAL_TRIES;
        self.disrupted = false;
        self.refused = false;
        self.list_unwatched = false;
    }

    /// The next event, or `None` once stopped (kube-runtime's `step`, the trampoline).
    pub(crate) async fn next_event(&mut self) -> Option<WatchEvent> {
        loop {
            if matches!(self.state, State::Stopped) {
                return None;
            }
            if let Some(delay) = self.pending_delay.take() {
                tokio::time::sleep(delay).await;
            }
            let state = std::mem::replace(&mut self.state, State::Empty);
            let (event, next) = self.step(state).await;
            self.state = next;
            if let Some(event) = event {
                return Some(event);
            }
        }
    }

    /// Progresses the watcher a single step, returning (event, state); a `None` event
    /// means "step again" (kube-runtime's `step_trampolined`).
    async fn step(&mut self, state: State) -> (Option<WatchEvent>, State) {
        match state {
            State::Empty => self.start_initial_list().await,
            State::InitPage {
                continue_token,
                objects,
                resource_version,
                started,
            } => {
                self.next_page(continue_token, objects, resource_version, started)
                    .await
            }
            State::InitialWatch { stream, permit } => self.initial_watch(stream, permit).await,
            State::InitListed {
                resource_version,
                resumed,
            } => self.start_watch(resource_version, resumed).await,
            State::Watching {
                resource_version,
                stream,
            } => self.watching(resource_version, stream).await,
            State::Stopped => (None, State::Stopped),
        }
    }

    /// `Empty`: a streaming list when the server may accept it, else the first page.
    async fn start_initial_list(&mut self) -> (Option<WatchEvent>, State) {
        self.page_limit = self.config.page_size;
        let first_page = State::InitPage {
            continue_token: None,
            objects: VecDeque::new(),
            resource_version: None,
            started: false,
        };
        let streaming = self.config.streaming_list == super::StreamingList::Auto
            && self.scheduler.streaming_list_allowed();
        if !streaming {
            return (None, first_page);
        }
        let request =
            match request::watch(&self.collection, &self.resource, &self.config, None, true) {
                Ok(request) => request,
                Err(error) => return self.fail(error.into(), State::Empty),
            };
        let permit = self.scheduler.acquire(self.config.priority).await;
        let deadline = self.deadline();
        match self.open(request, deadline).await {
            Ok(response) => {
                if let Err(failure) = self.check_watch_media_type(&response) {
                    return self.fail(failure, State::Empty);
                }
                let stream = OpenWatch::new(response, deadline);
                (
                    Some(WatchEvent::InitStarted),
                    State::InitialWatch { stream, permit },
                )
            }
            // 400 or 422: this server refuses `sendInitialEvents` (feature gate off, or
            // before 1.27); list with pages instead, for every watch of the context.
            Err(Failure::Status { status: 400, .. } | Failure::Status { status: 422, .. }) => {
                debug!(
                    resource = %self.resource.plural,
                    "streaming list refused, falling back to a paginated list"
                );
                self.scheduler.note_streaming_list_refused();
                (None, first_page)
            }
            // The user may not watch, which says nothing of the list: its own answer decides.
            // The server does know streaming lists, so the other watches still try them.
            Err(Failure::Status { status: 403, .. }) => {
                debug!(
                    resource = %self.resource.plural,
                    "watch refused, asking for a paginated list"
                );
                (None, first_page)
            }
            Err(failure) => self.fail(failure, State::Empty),
        }
    }

    /// `InitPage`: emit the buffered items, then fetch the next page or finish.
    async fn next_page(
        &mut self,
        continue_token: Option<String>,
        mut objects: VecDeque<Box<RawValue>>,
        resource_version: Option<String>,
        started: bool,
    ) -> (Option<WatchEvent>, State) {
        if let Some(next) = objects.pop_front() {
            return (
                Some(WatchEvent::InitApplied(RawObject::new(next))),
                State::InitPage {
                    continue_token,
                    objects,
                    resource_version,
                    started,
                },
            );
        }
        // The last page is drained: move on to the watch.
        if started
            && continue_token.is_none()
            && let Some(resource_version) = resource_version
        {
            // Not accepted yet: the watch request that follows may still be refused.
            self.list_unwatched = true;
            return (
                Some(WatchEvent::InitDone),
                State::InitListed {
                    resource_version,
                    resumed: false,
                },
            );
        }
        match self.fetch_page(continue_token).await {
            Ok(page) => {
                let resource_version = page.resource_version();
                let continue_token = page.continue_token();
                if resource_version.is_none() && continue_token.is_none() {
                    return self.fail(Failure::NoResourceVersion, State::Empty);
                }
                let event = (!started).then_some(WatchEvent::InitStarted);
                (
                    event,
                    State::InitPage {
                        continue_token,
                        objects: page.into_items().into(),
                        resource_version,
                        started: true,
                    },
                )
            }
            // A failed page (an expired `continue` token gives 410) restarts the list.
            Err(failure) => self.fail(failure, State::Empty),
        }
    }

    /// One LIST page. A body over [`WatchConfig::max_page_bytes`] is not an error at
    /// once: the same page (same `continue` token, which does not encode the limit) is
    /// asked again with half the `limit`, down to [`MIN_PAGE_SIZE`].
    async fn fetch_page(&mut self, continue_token: Option<String>) -> Result<ListPage, Failure> {
        loop {
            match self.fetch_page_once(continue_token.clone()).await {
                Err(Failure::Transport(TransportError::BodyTooLarge { .. }))
                    if self.page_limit > MIN_PAGE_SIZE =>
                {
                    self.page_limit = (self.page_limit / 2).max(MIN_PAGE_SIZE);
                    debug!(
                        resource = %self.resource.plural,
                        limit = self.page_limit,
                        "list page too large, asking again with a smaller limit"
                    );
                }
                result => return result,
            }
        }
    }

    /// One LIST request with the current `limit`, under a scheduler permit and the
    /// client deadline. For a metadata-only resource, the media type is checked before
    /// the body is read, and the list `kind` and the `kind` of every item before the
    /// page is returned, so that nothing of a page in another form is emitted.
    async fn fetch_page_once(
        &mut self,
        continue_token: Option<String>,
    ) -> Result<ListPage, Failure> {
        let request = request::list_page(
            &self.collection,
            &self.resource,
            &self.config,
            self.page_limit,
            continue_token,
        )?;
        let _permit = self.scheduler.acquire(self.config.priority).await;
        let deadline = self.deadline();
        let response = self.open(request, deadline).await?;
        let metadata_only = self.resource.metadata_only;
        if metadata_only && !media::metadata_media_type_ok(&content_type(&response)) {
            return Err(Failure::METADATA_BODY);
        }
        let body = timeout_at(
            deadline,
            response
                .into_body()
                .collect_limited(self.config.max_page_bytes),
        )
        .await
        .map_err(|_| Failure::Deadline)?
        .map_err(Failure::Transport)?;
        if metadata_only {
            let head = ListHead::parse(&body).map_err(|_| Failure::Invalid)?;
            if !media::is_metadata_list_kind(head.kind()) {
                return Err(Failure::METADATA_BODY);
            }
        }
        let page = ListPage::parse(&body).map_err(|_| Failure::Invalid)?;
        if metadata_only {
            for item in page.items() {
                let head =
                    ObjectHead::parse(item.get().as_bytes()).map_err(|_| Failure::Invalid)?;
                if !media::is_metadata_object_kind(head.kind()) {
                    return Err(Failure::METADATA_BODY);
                }
            }
        }
        Ok(page)
    }

    /// `InitialWatch`: the initial events of a streaming list, until the bookmark
    /// annotated `k8s.io/initial-events-end`.
    async fn initial_watch(
        &mut self,
        mut stream: OpenWatch,
        permit: ListPermit,
    ) -> (Option<WatchEvent>, State) {
        let line = match self.next_line(&mut stream).await {
            Line::Data(line) => line,
            Line::End => {
                // The stream ended before its last initial event: this server (or a
                // proxy) does not really serve streaming lists. Paginate instead.
                debug!(
                    resource = %self.resource.plural,
                    "streaming list ended early, falling back to a paginated list"
                );
                self.scheduler.note_streaming_list_refused();
                return (None, State::Empty);
            }
            Line::Failed(error) => return self.fail(Failure::Transport(error), State::Empty),
            Line::Deadline => return self.fail(Failure::Deadline, State::Empty),
        };
        let parsed = match parse_line(&line) {
            Ok(parsed) => parsed,
            Err(_) => return self.fail(Failure::Invalid, State::Empty),
        };
        match parsed {
            ParsedLine::Added(object, head) | ParsedLine::Modified(object, head) => {
                if let Err(failure) = self.check_object_kind(&head) {
                    return self.fail(failure, State::Empty);
                }
                (
                    Some(WatchEvent::InitApplied(object)),
                    State::InitialWatch { stream, permit },
                )
            }
            ParsedLine::Deleted(..) => {
                // Kubernetes says these cannot happen during the initial events.
                warn!(resource = %self.resource.plural, "deleted event during a streaming list");
                (None, State::InitialWatch { stream, permit })
            }
            ParsedLine::Bookmark(head) if head.ends_initial_events() => {
                match head.resource_version() {
                    Some(version) => {
                        drop(permit);
                        self.note_accepted();
                        (
                            Some(WatchEvent::InitDone),
                            State::Watching {
                                resource_version: version.to_string(),
                                stream,
                            },
                        )
                    }
                    None => self.fail(Failure::NoResourceVersion, State::Empty),
                }
            }
            ParsedLine::Bookmark(_) | ParsedLine::Unknown => {
                (None, State::InitialWatch { stream, permit })
            }
            ParsedLine::Error(code) => self.fail(status_failure(code), State::Empty),
        }
    }

    /// `InitListed`: start a watch from `resource_version`.
    async fn start_watch(
        &mut self,
        resource_version: String,
        resumed: bool,
    ) -> (Option<WatchEvent>, State) {
        let retry = State::InitListed {
            resource_version: resource_version.clone(),
            resumed: true,
        };
        let request = match request::watch(
            &self.collection,
            &self.resource,
            &self.config,
            Some(&resource_version),
            false,
        ) {
            Ok(request) => request,
            Err(error) => return self.fail(error.into(), retry),
        };
        let deadline = self.deadline();
        match self.open(request, deadline).await {
            Ok(response) => {
                if let Err(failure) = self.check_watch_media_type(&response) {
                    return self.fail(failure, retry);
                }
                if std::mem::take(&mut self.watch_refused) && resumed {
                    // Watching is allowed again after the refusal that followed the
                    // list: list again, so that the scope comes back live.
                    return (None, State::Empty);
                }
                let stream = OpenWatch::new(response, deadline);
                self.note_accepted();
                // A successful resume from the last resourceVersion is a proof of life.
                let event = resumed.then_some(WatchEvent::Heartbeat);
                (
                    event,
                    State::Watching {
                        resource_version,
                        stream,
                    },
                )
            }
            // 410 Gone: the version left the server's window, relist.
            Err(failure @ Failure::Status { status: 410, .. }) => self.fail(failure, State::Empty),
            // The list was allowed, not the watch: resume from that list, slowly.
            Err(failure @ Failure::Status { status: 403, .. }) if self.list_unwatched => {
                self.watch_refused = true;
                self.fail(failure, retry)
            }
            Err(failure) => self.fail(failure, retry),
        }
    }

    /// `Watching`: one line of the watch.
    async fn watching(
        &mut self,
        resource_version: String,
        mut stream: OpenWatch,
    ) -> (Option<WatchEvent>, State) {
        let resume = |resource_version: String| State::InitListed {
            resource_version,
            resumed: true,
        };
        let line = match self.next_line(&mut stream).await {
            Line::Data(line) => line,
            Line::End => {
                // The server closed the watch (its `timeoutSeconds`): resume at once.
                if stream.saw_line || stream.opened_at.elapsed() >= MIN_HEALTHY_WATCH {
                    self.backoff.reset();
                } else {
                    self.pending_delay = Some(self.backoff.next_delay());
                }
                return (None, resume(resource_version));
            }
            Line::Failed(error) => {
                return self.fail(Failure::Transport(error), resume(resource_version));
            }
            Line::Deadline => {
                if stream.saw_line {
                    // The server kept a busy watch open past its timeout: resume.
                    return (None, resume(resource_version));
                }
                // Nothing at all by the deadline: a half-open connection.
                return self.fail(Failure::Deadline, resume(resource_version));
            }
        };
        let parsed = match parse_line(&line) {
            Ok(parsed) => parsed,
            Err(_) => return self.fail(Failure::Invalid, resume(resource_version)),
        };
        let (object, head, make): (RawObject, ObjectHead, fn(RawObject) -> WatchEvent) =
            match parsed {
                ParsedLine::Added(object, head) => (object, head, WatchEvent::Added),
                ParsedLine::Modified(object, head) => (object, head, WatchEvent::Modified),
                ParsedLine::Deleted(object, head) => (object, head, WatchEvent::Deleted),
                ParsedLine::Bookmark(head) => {
                    let resource_version = head
                        .resource_version()
                        .map_or(resource_version, str::to_string);
                    self.backoff.reset();
                    return (
                        Some(WatchEvent::Bookmark),
                        State::Watching {
                            resource_version,
                            stream,
                        },
                    );
                }
                ParsedLine::Error(code) => {
                    let failure = status_failure(code);
                    let next = if matches!(failure, Failure::Status { status: 410, .. }) {
                        State::Empty
                    } else {
                        resume(resource_version)
                    };
                    return self.fail(failure, next);
                }
                ParsedLine::Unknown => {
                    return (
                        None,
                        State::Watching {
                            resource_version,
                            stream,
                        },
                    );
                }
            };
        if let Err(failure) = self.check_object_kind(&head) {
            return self.fail(failure, State::Empty);
        }
        let Some(version) = head.resource_version() else {
            return self.fail(Failure::NoResourceVersion, State::Empty);
        };
        let resource_version = version.to_string();
        self.backoff.reset();
        (
            Some(make(object)),
            State::Watching {
                resource_version,
                stream,
            },
        )
    }

    /// The client deadline of a request sent now: `timeoutSeconds` + margin.
    fn deadline(&self) -> Instant {
        Instant::now()
            + Duration::from_secs(u64::from(self.config.timeout_seconds))
            + self.config.deadline_margin
    }

    /// Sends `request` and waits for its headers until `deadline`. A non-success status
    /// is a failure; its body is never read. For a metadata-only resource, 406 and 415
    /// mean the metadata form cannot be served: a permanent failure.
    async fn open(
        &mut self,
        request: crate::live::ApiRequest,
        deadline: Instant,
    ) -> Result<ApiResponse, Failure> {
        let response = timeout_at(deadline, self.transport.send(request))
            .await
            .map_err(|_| Failure::Deadline)?
            .map_err(Failure::Transport)?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if self.resource.metadata_only && media::is_metadata_refusal_status(status) {
            return Err(Failure::MetadataUnsupported {
                http_status: Some(status.as_u16()),
            });
        }
        Err(Failure::Status {
            status: status.as_u16(),
            retry_after: retry_after(response.headers(), now_millis()),
        })
    }

    /// The next line of `stream`, until its deadline.
    async fn next_line(&mut self, stream: &mut OpenWatch) -> Line {
        let read = stream.body.next_line(self.config.max_line_bytes);
        match timeout_at(stream.deadline, read).await {
            Err(_) => Line::Deadline,
            Ok(None) => Line::End,
            Ok(Some(Err(error))) => Line::Failed(error),
            Ok(Some(Ok(line))) => {
                stream.saw_line = true;
                Line::Data(line)
            }
        }
    }

    /// For a metadata-only resource, the media type of a watch response.
    fn check_watch_media_type(&self, response: &ApiResponse) -> Result<(), Failure> {
        if self.resource.metadata_only && !media::metadata_media_type_ok(&content_type(response)) {
            return Err(Failure::METADATA_BODY);
        }
        Ok(())
    }

    /// For a metadata-only resource, the `kind` of a watched object: only
    /// `PartialObjectMetadata` (a full `Secret` stops the watch before it is emitted).
    fn check_object_kind(&self, head: &ObjectHead) -> Result<(), Failure> {
        if self.resource.metadata_only && !media::is_metadata_object_kind(head.kind()) {
            return Err(Failure::METADATA_BODY);
        }
        Ok(())
    }

    /// Turns `failure` into an `Error` event, sets the delay before the next step, and
    /// moves to `next` (or to `Stopped` for a permanent failure).
    fn fail(&mut self, failure: Failure, next: State) -> (Option<WatchEvent>, State) {
        let (code, http_status) = match &failure {
            Failure::Status { status, .. } => {
                let code = StatusCode::from_u16(*status)
                    .ok()
                    .and_then(code_for_status)
                    .unwrap_or(Code::WatchError);
                (code, Some(*status))
            }
            Failure::Transport(error) => (error.code(), None),
            Failure::Deadline => (Code::WatchUnreachable, None),
            Failure::Invalid | Failure::NoResourceVersion => (Code::WatchError, None),
            Failure::MetadataUnsupported { http_status } => {
                (Code::WatchMetadataUnsupported, *http_status)
            }
        };
        let code = asked_again(code);
        if matches!(failure, Failure::MetadataUnsupported { .. }) {
            warn!(
                resource = %self.resource.plural,
                %code,
                "metadata-only form refused by the server, watch stopped"
            );
            let event = WatchEvent::Error(WatchFailure {
                code,
                http_status,
                retry_in: None,
                permanent: true,
            });
            return (Some(event), State::Stopped);
        }
        if is_connection_loss(&failure) {
            self.disrupted = true;
        }
        let refusal = matches!(failure, Failure::Status { status: 403, .. });
        let delay = match &failure {
            Failure::Status { status: 410, .. } => self.backoff.relist_delay(),
            // A server that just came back may refuse until its RBAC caches are synced.
            Failure::Status { status: 403, .. } if self.disrupted && self.fast_refusals > 0 => {
                let index = backoff::FAST_REFUSAL_TRIES - self.fast_refusals;
                self.fast_refusals -= 1;
                backoff::fast_refusal_delay(index, self.config.refusal_retry)
            }
            // Refusals need an admin or the user: retry slowly.
            Failure::Status {
                status: 401 | 403, ..
            }
            | Failure::Transport(TransportError::Credentials(_)) => {
                backoff::slow_retry_delay(self.config.refusal_retry)
            }
            Failure::Status {
                status: 429,
                retry_after,
            } => self.backoff.throttled_delay(*retry_after),
            _ => self.backoff.next_delay(),
        };
        // After a refusal the watch lists again: its scope shows the refusal, and a
        // resume would never make it live again. A watch request refused before any was
        // accepted from the watcher's own list resumes instead (see `watch_refused`).
        let next = if refusal && !self.watch_refused {
            State::Empty
        } else {
            next
        };
        if refusal && self.refused {
            debug!(
                resource = %self.resource.plural,
                %code,
                retry_in_ms = delay.as_millis(),
                "watch refused again"
            );
        } else if refusal {
            warn!(resource = %self.resource.plural, %code, "watch refused");
        } else {
            debug!(
                resource = %self.resource.plural,
                %code,
                status = ?http_status,
                retry_in_ms = delay.as_millis(),
                "watch failed"
            );
        }
        self.refused |= refusal;
        self.pending_delay = Some(delay);
        let event = WatchEvent::Error(WatchFailure {
            code,
            http_status,
            retry_in: Some(delay),
            permanent: false,
        });
        (Some(event), next)
    }
}

/// Whether `failure` is a connection loss: the server went away or answered as one
/// that is restarting (a cut connection, no answer by the deadline, a 5xx).
fn is_connection_loss(failure: &Failure) -> bool {
    match failure {
        Failure::Transport(error) => matches!(
            error,
            TransportError::Unreachable { .. }
                | TransportError::ConnectionLost { .. }
                | TransportError::Timeout { .. }
                | TransportError::BodyInterrupted
        ),
        Failure::Deadline => true,
        Failure::Status { status, .. } => (500..=599).contains(status),
        Failure::Invalid | Failure::NoResourceVersion | Failure::MetadataUnsupported { .. } => {
            false
        }
    }
}

/// The failure of an `ERROR` event with `code` (a missing code is a server error).
fn status_failure(code: Option<u16>) -> Failure {
    Failure::Status {
        status: code.unwrap_or(500),
        retry_after: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_parsed_without_copying_errors() {
        let parsed = parse_line(
            br#"{"type":"ERROR","object":{"kind":"Status","code":410,"message":"kd-witness"}}"#,
        )
        .unwrap();
        assert!(matches!(parsed, ParsedLine::Error(Some(410))));
        let parsed = parse_line(
            br#"{"type":"ADDED","object":{"kind":"Pod","metadata":{"resourceVersion":"3"}}}"#,
        )
        .unwrap();
        let ParsedLine::Added(object, head) = parsed else {
            panic!("an added object");
        };
        assert_eq!(head.resource_version(), Some("3"));
        assert!(object.json().contains("\"Pod\""));
        assert!(parse_line(b"not json").is_err());
    }
}
