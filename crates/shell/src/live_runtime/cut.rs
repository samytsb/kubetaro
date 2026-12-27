//! A reading of a page that the network cuts says nothing of the cluster (rule L3 of
//! `docs/behaviour.md`): the answer on screen stays, and the page reads again later.
//!
//! - On the `kd-io` thread, a [`Line`] is the transport of one reading: it notes whether the
//!   network cut it.
//! - On the engine thread, [`Cuts`] says when a page that was cut may read again.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::future::BoxFuture;
use futures_util::{StreamExt, stream};
use kd_api::UnixMillis;
use kd_api::time::{DurationMillis, has_come};
use kd_core::live::{ApiRequest, ApiResponse, ApiTransport, BodyStream, HasCode, TransportError};

use super::{ClusterSession, EngineInput};
use crate::reach::is_cut;

/// The time before a page that the network cut reads again, when no watch says that the
/// network is away.
const AGAIN_MS: DurationMillis = 30_000;

/// How many times in a row it does. The watches say by then that the network is away; when
/// they do not, something else always cuts it: the page says what misses, and waits for the user.
const TRIES: u8 = 3;

/// The transport of one reading, that notes what the network cut.
#[derive(Clone)]
pub(super) struct Line {
    transport: Arc<dyn ApiTransport>,
    said: Arc<Said>,
    /// A request was answered.
    answered: Arc<AtomicBool>,
}

/// What came of the requests of a reading.
#[derive(Default)]
struct Said {
    /// One never reached the cluster, or its answer was cut.
    lost: AtomicBool,
    /// One waited for nothing.
    silent: AtomicBool,
}

impl Said {
    fn note(&self, error: &TransportError) {
        let flag = match error {
            TransportError::Timeout { .. } => &self.silent,
            TransportError::BodyInterrupted => &self.lost,
            error if is_cut(error.code()) => &self.lost,
            _ => return,
        };
        flag.store(true, Ordering::Relaxed);
    }
}

/// A request that waits for its answer.
struct Waits<'a> {
    said: &'a Said,
    answered: bool,
}

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        // The deadline of the reader came before the one of the transport.
        if !self.answered {
            self.said.silent.store(true, Ordering::Relaxed);
        }
    }
}

impl Line {
    /// A new reading over `session`.
    pub(super) fn of(session: &ClusterSession) -> Self {
        Line {
            transport: session.transport.clone(),
            said: Arc::default(),
            answered: Arc::default(),
        }
    }

    /// The transport of another part of the same reading: what cuts one leaves the other.
    pub(super) fn part(&self) -> Self {
        Line {
            said: Arc::default(),
            ..self.clone()
        }
    }

    /// The cluster answered a request of the reading that is not of this line.
    pub(super) fn note_answer(&self) {
        self.answered.store(true, Ordering::Relaxed);
    }

    /// Whether the network cut the reading. A cluster that answered a part of it is slow, not
    /// away.
    fn was_cut(&self) -> bool {
        let is = |flag: &AtomicBool| flag.load(Ordering::Relaxed);
        is(&self.said.lost) || (is(&self.said.silent) && !is(&self.answered))
    }

    /// What the engine thread is told of the reading that gave `input`.
    pub(super) fn tells(&self, input: EngineInput) -> EngineInput {
        if self.was_cut() {
            EngineInput::Cut(Box::new(input))
        } else {
            input
        }
    }
}

impl ApiTransport for Line {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        Box::pin(async move {
            let mut waits = Waits {
                said: &self.said,
                answered: false,
            };
            let answer = self.transport.send(request).await;
            waits.answered = true;
            match &answer {
                Ok(_) => self.note_answer(),
                Err(error) => self.said.note(error),
            }
            let said = self.said.clone();
            let chunks = |body: BodyStream| {
                stream::unfold(body, |mut body| async move {
                    let chunk = body.next_chunk().await?;
                    Some((chunk, body))
                })
            };
            answer.map(|response| {
                response.map(|body| {
                    BodyStream::new(chunks(body).inspect(move |chunk| {
                        if let Err(error) = chunk {
                            said.note(error);
                        }
                    }))
                })
            })
        })
    }
}

/// What reads for a page, or for the detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Page {
    Access,
    Talk,
    Sizing,
    Upgrade,
    Scans,
    Compliance,
    /// The object of the open detail.
    Object,
}

impl Page {
    /// The page that waits for `input`.
    pub(super) fn of(input: &EngineInput) -> Option<Self> {
        Some(match input {
            EngineInput::Access(_) => Page::Access,
            EngineInput::Talk(_) => Page::Talk,
            EngineInput::Sizing(_) => Page::Sizing,
            EngineInput::Upgrade(_) => Page::Upgrade,
            EngineInput::Scans(_) => Page::Scans,
            EngineInput::Compliance(_) => Page::Compliance,
            _ => return None,
        })
    }
}

/// The pages the network cut, until it is back or the user asks again.
#[derive(Debug, Default)]
pub(super) struct Cuts(BTreeMap<Page, Cut>);

#[derive(Debug, Default)]
struct Cut {
    at: UnixMillis,
    times: u8,
}

impl Cuts {
    /// The network cut a reading of `page`. Its parts, cut one after the other, are one time.
    pub(super) fn note(&mut self, page: Page, now: UnixMillis) {
        let cut = self.0.entry(page).or_default();
        if cut.times == 0 || cut.has_waited(now) {
            cut.times = cut.times.saturating_add(1);
        }
        cut.at = now;
    }

    /// Whether the reading of `page` that is cut at `now` was the last one it tries by itself.
    pub(super) fn gives_up(&self, page: Page, now: UnixMillis) -> bool {
        (self.0.get(&page))
            .is_some_and(|cut| cut.times > TRIES || (cut.times == TRIES && cut.has_waited(now)))
    }

    /// `page` reads at once: the user asks, or it was read.
    pub(super) fn forget(&mut self, page: Page) {
        self.0.remove(&page);
    }

    /// The network is back.
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// Whether `page` waits before it reads over what it shows.
    pub(super) fn holds_back(&self, page: Page, now: UnixMillis) -> bool {
        self.0.get(&page).is_some_and(|cut| !cut.has_waited(now))
    }

    /// Whether `page` was cut, and tries again now.
    pub(super) fn is_over(&self, page: Page, now: UnixMillis) -> bool {
        (self.0.get(&page)).is_some_and(|cut| cut.times <= TRIES && cut.has_waited(now))
    }
}

impl Cut {
    fn has_waited(&self, now: UnixMillis) -> bool {
        has_come(self.at.saturating_add(AGAIN_MS), now, AGAIN_MS)
    }
}

#[cfg(test)]
mod tests {
    use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    use super::*;

    const NOW: UnixMillis = 1_800_000_000_000;

    fn no_route() -> TransportError {
        TransportError::Unreachable {
            server: "https://cluster.test".to_string(),
            reason: "no route".to_string(),
        }
    }

    fn silence() -> TransportError {
        TransportError::Timeout {
            server: "https://cluster.test".to_string(),
        }
    }

    fn line_of(server: &FakeApiServer) -> Line {
        Line::of(&ClusterSession {
            transport: Arc::new(server.clone()),
            context: "dev".to_string(),
            user: None,
        })
    }

    fn get(path: &str) -> ApiRequest {
        http::Request::get(path)
            .body(Vec::new())
            .expect("a request")
    }

    /// Whether a reading of `answers`, one request each, was cut.
    async fn is_cut_by(answers: Vec<FakeResponse>) -> bool {
        let server = FakeApiServer::new();
        let line = line_of(&server);
        for (index, answer) in answers.into_iter().enumerate() {
            let path = format!("/{index}");
            server.on(RouteMatch::get(&path), answer);
            if let Ok(response) = line.send(get(&path)).await {
                let _ = response.into_body().collect_limited(1_000).await;
            }
        }
        line.was_cut()
    }

    #[tokio::test]
    async fn only_the_network_cuts_a_reading() {
        let read = || FakeResponse::json(200, "{}");
        let whole = vec![read(), FakeResponse::status(403), FakeResponse::status(500)];
        assert!(!is_cut_by(whole).await);
        assert!(is_cut_by(vec![read(), FakeResponse::fail(no_route())]).await);
        let half = FakeResponse::json(200, "{").then_fail(TransportError::BodyInterrupted);
        assert!(is_cut_by(vec![half]).await);
        assert!(is_cut_by(vec![FakeResponse::fail(silence())]).await);
        // It answered a part: it is slow.
        assert!(!is_cut_by(vec![read(), FakeResponse::fail(silence())]).await);
    }

    /// The deadline of a reader can come before the one of the transport.
    #[tokio::test]
    async fn a_silence_that_its_reader_gives_up_on_is_a_cut_too() {
        let server = FakeApiServer::new();
        server.on(RouteMatch::get("/slow"), FakeResponse::hang());
        let line = line_of(&server);
        let gives_up = std::time::Duration::from_millis(1);
        let answer = tokio::time::timeout(gives_up, line.send(get("/slow"))).await;
        assert!(answer.is_err(), "it never answers");
        assert!(line.was_cut());
        // It answered beside it: it is slow.
        line.note_answer();
        assert!(!line.was_cut());
    }

    #[test]
    fn a_page_that_was_cut_waits_and_does_not_try_for_ever() {
        let mut cuts = Cuts::default();
        assert!(!cuts.holds_back(Page::Access, NOW));
        let mut now = NOW;
        for _ in 0..TRIES {
            assert!(!cuts.gives_up(Page::Access, now));
            // Two parts of one reading.
            cuts.note(Page::Access, now);
            now += 1_000;
            cuts.note(Page::Access, now);
            assert!(!cuts.gives_up(Page::Access, now));
            assert!(cuts.holds_back(Page::Access, now + AGAIN_MS - 1));
            assert!(!cuts.holds_back(Page::Talk, now));
            now += AGAIN_MS;
            assert!(!cuts.holds_back(Page::Access, now));
            assert!(cuts.is_over(Page::Access, now));
        }
        for _ in 0..2 {
            assert!(cuts.gives_up(Page::Access, now));
            cuts.note(Page::Access, now);
            now += 100 * AGAIN_MS;
            assert!(!cuts.is_over(Page::Access, now));
        }
        cuts.forget(Page::Access);
        assert!(!cuts.gives_up(Page::Access, now));
    }
}
