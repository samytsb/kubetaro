//! The host side of the volumes nearly full, which are problems (I3): when the Prometheus of the
//! context is asked for them, and what the issue list is told. Private: it uses kd-core.
//!
//! The live host owns one [`VolumeWatch`] on its engine thread. Nothing is asked until the UI names
//! the Service the user picked ([`kd_api::Command::WatchVolumes`]), then, whatever shows:
//! - one light request as soon as the host is connected, so that what is full already is known
//!   before the notifications start (I8), then one every [`REFRESH_MS`];
//! - one that failed is sent again after [`RETRY_MS`], or [`REFRESH_MS`] when it would fail the same
//!   way. What was read before stands until it is [`KEEP_MS`] old: then nobody can tell, and the
//!   issues go without being told as resolved.
//!
//! Nothing says on the screen that this reading failed: the list of the claims does (M25).

use kd_api::time::DurationMillis;
use kd_api::usage_history::PrometheusTarget;
use kd_api::{Code, Command, Params, UnixMillis};
use kd_core::issues::FullVolume;

use crate::volume_usage::{KEEP_MS, RETRY_MS, is_lasting, is_past};

/// The time between two reads.
pub(crate) const REFRESH_MS: DurationMillis = 10 * 60_000;

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VolumeWatchTask {
    /// Read the volumes nearly full; answer a [`VolumeWatchInput`].
    Read {
        /// Number of the read.
        id: u64,
        /// The Service to ask.
        target: PrometheusTarget,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered to the read `id`.
#[derive(Debug)]
pub(crate) struct VolumeWatchInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// The volumes nearly full, or why they cannot be read.
    pub(crate) result: Result<Vec<FullVolume>, (Code, Params)>,
}

/// The Service watched.
#[derive(Debug)]
struct Watched {
    target: PrometheusTarget,
    /// When to read next.
    due: UnixMillis,
    /// The number of the read in flight.
    reading: Option<u64>,
    /// When it answered last.
    read_at: Option<UnixMillis>,
}

/// The volumes nearly full of the context.
#[derive(Debug, Default)]
pub(crate) struct VolumeWatch {
    last_id: u64,
    watched: Option<Watched>,
    /// What the issue list must be told: the volumes, or that nobody can tell.
    news: Option<Option<Vec<FullVolume>>>,
}

crate::host::forgets!(VolumeWatch);

impl VolumeWatch {
    /// Takes [`Command::WatchVolumes`]. A `stale` one (of another context) says nothing.
    pub(crate) fn handle(&mut self, command: &Command, stale: bool) -> Option<VolumeWatchTask> {
        let Command::WatchVolumes { prometheus } = command else {
            return None;
        };
        let target = prometheus.as_ref().filter(|target| target.is_valid());
        let watched = self.watched.as_ref();
        if stale || watched.map(|watched| &watched.target) == target {
            return None;
        }
        let was_reading = watched.is_some_and(|watched| watched.reading.is_some());
        // The volumes of one are not those of the other.
        self.news = Some(None);
        self.watched = target.map(|target| Watched {
            target: target.clone(),
            due: 0,
            reading: None,
            read_at: None,
        });
        was_reading.then_some(VolumeWatchTask::Cancel)
    }

    /// The read to start now, when one is due and the host is `connected`.
    pub(crate) fn tick(&mut self, now: UnixMillis, connected: bool) -> Option<VolumeWatchTask> {
        let watched = self.watched.as_mut()?;
        if watched.read_at.is_some_and(|at| is_past(at, now, KEEP_MS)) {
            watched.read_at = None;
            self.news = Some(None);
        }
        // Further than any pace: the clock went back.
        let due = now >= watched.due || watched.due > now.saturating_add(REFRESH_MS);
        if !connected || watched.reading.is_some() || !due {
            return None;
        }
        self.last_id += 1;
        watched.reading = Some(self.last_id);
        Some(VolumeWatchTask::Read {
            id: self.last_id,
            target: watched.target.clone(),
        })
    }

    /// Takes what the I/O side answered; an answer nobody waits for is dropped.
    pub(crate) fn apply(&mut self, input: VolumeWatchInput, now: UnixMillis) {
        let watched = self.watched.as_mut();
        let Some(watched) = watched.filter(|watched| watched.reading == Some(input.id)) else {
            return;
        };
        watched.reading = None;
        let wait = match input.result {
            Ok(volumes) => {
                watched.read_at = Some(now);
                self.news = Some(Some(volumes));
                REFRESH_MS
            }
            Err((code, _)) if is_lasting(code) => REFRESH_MS,
            Err(_) => RETRY_MS,
        };
        watched.due = now.saturating_add(wait);
    }

    /// The session ended: what was in flight is over. The next one reads again.
    pub(crate) fn session_ended(&mut self) {
        if let Some(watched) = &mut self.watched
            && watched.reading.take().is_some()
        {
            watched.due = 0;
        }
    }

    /// What the issue list must be told, once: the volumes nearly full, or `None` inside when
    /// nobody can tell any more.
    pub(crate) fn take_news(&mut self) -> Option<Option<Vec<FullVolume>>> {
        self.news.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: UnixMillis = 1_800_000_000_000;
    const MINUTE: DurationMillis = 60_000;

    fn watch(service: &str) -> Command {
        Command::WatchVolumes {
            prometheus: PrometheusTarget::parse(service),
        }
    }

    fn id_of(task: Option<VolumeWatchTask>) -> u64 {
        match task {
            Some(VolumeWatchTask::Read { id, .. }) => id,
            other => panic!("a read: {other:?}"),
        }
    }

    fn answer(watch: &mut VolumeWatch, id: u64, code: Option<Code>, now: UnixMillis) {
        let result = code.map_or(Ok(Vec::new()), |code| Err((code, Params::new())));
        watch.apply(VolumeWatchInput { id, result }, now);
    }

    #[test]
    fn it_reads_every_ten_minutes_and_only_with_a_prometheus() {
        let mut host = VolumeWatch::default();
        assert_eq!(host.tick(NOW, true), None);
        let none = Command::WatchVolumes { prometheus: None };
        assert_eq!(host.handle(&none, false), None);
        assert_eq!(host.take_news(), None, "there was nothing to forget");

        let one = watch("monitoring/prometheus:9090");
        assert_eq!(host.handle(&one, true), None);
        assert_eq!(host.tick(NOW, true), None, "of another context");
        assert_eq!(host.handle(&one, false), None);
        assert_eq!(host.tick(NOW, false), None, "not connected");
        let id = id_of(host.tick(NOW, true));
        assert_eq!(host.tick(NOW, true), None, "one at a time");
        answer(&mut host, id, None, NOW);
        assert_eq!(host.take_news(), Some(Some(Vec::new())));
        assert_eq!(host.take_news(), None);
        // The same Service said again (another partition) asks for nothing.
        assert_eq!(host.handle(&one, false), None);
        assert_eq!(host.take_news(), None);
        assert_eq!(host.tick(NOW + 10 * MINUTE - 1, true), None);
        let id = id_of(host.tick(NOW + 10 * MINUTE, true));

        // Another one: the answer of the first is not its own.
        let cancel = host.handle(&watch("monitoring/thanos:9090"), false);
        assert_eq!(cancel, Some(VolumeWatchTask::Cancel));
        assert_eq!(host.take_news(), Some(None));
        answer(&mut host, id, None, NOW + 10 * MINUTE);
        assert_eq!(host.take_news(), None);
        id_of(host.tick(NOW + 10 * MINUTE, true));
        assert_eq!(host.handle(&none, false), Some(VolumeWatchTask::Cancel));
        assert_eq!(host.tick(NOW + 60 * MINUTE, true), None);
    }

    #[test]
    fn what_was_read_stands_for_a_while_when_the_prometheus_fails() {
        let mut host = VolumeWatch::default();
        host.handle(&watch("monitoring/prometheus:9090"), false);
        let id = id_of(host.tick(NOW, true));
        answer(&mut host, id, None, NOW);
        assert!(host.take_news().is_some());

        let mut at = NOW + 10 * MINUTE;
        let id = id_of(host.tick(at, true));
        answer(&mut host, id, Some(Code::UsageHistoryUnreachable), at);
        assert_eq!(host.take_news(), None);
        assert_eq!(host.tick(at + 2 * MINUTE - 1, true), None);
        at += 2 * MINUTE;
        let id = id_of(host.tick(at, true));
        // It would say the same: at the pace of the others.
        answer(&mut host, id, Some(Code::UsageHistoryForbidden), at);
        assert_eq!(host.tick(at + 2 * MINUTE, true), None);
        assert_eq!(host.take_news(), None);
        assert_eq!(host.tick(NOW + 15 * MINUTE, true), None);
        assert_eq!(host.take_news(), Some(None), "too old to be the present");
        id_of(host.tick(at + 10 * MINUTE, true));

        // The session ends with the read: the next one asks at once.
        host.session_ended();
        id_of(host.tick(at + 10 * MINUTE + 1, true));
    }

    #[test]
    fn the_assistant_is_told_that_a_volume_is_nearly_full_and_not_how_much() {
        use kd_api::issues::{
            Affected, Issue, IssueArea, IssueFacts, IssueId, IssueList, IssueObject, IssueReason,
            IssueSeverity, VolumeFill,
        };
        use kd_api::volume_usage::{Filled, VolumeLimit};
        use kd_api::{Kind, KindList, ObjectKey, resources::ResourceId};
        use kd_core::model::State;

        let kind = Kind::Resource(ResourceId::of("", "persistentvolumeclaims"));
        let key = ObjectKey::namespaced(kind, "shop", "data-db-0");
        let reason = IssueReason::VolumeNearlyFull;
        let filled = Filled {
            used: 94_217,
            total: 98_304,
        };
        let mut list = IssueList::empty(NOW);
        list.open.push(Issue {
            id: IssueId::new("PersistentVolumeClaim", &key, reason),
            severity: IssueSeverity::NeedsAttention,
            reason,
            area: IssueArea::Storage,
            cause: IssueObject {
                key,
                kind: "PersistentVolumeClaim".to_string(),
                state: None,
                message: None,
                message_at: None,
            },
            facts: IssueFacts {
                volume: Some(VolumeFill {
                    limit: VolumeLimit::Bytes,
                    filled,
                }),
                ..IssueFacts::default()
            },
            since: None,
            since_observed: true,
            affected: Affected::default(),
            warnings: 0,
            members: Vec::new(),
            chain: None,
            chain_cause: None,
        });
        let crate::assistant_host::HeldAnswer::Text { text, .. } =
            crate::assistant_host::issues(&list, &State::new(), &KindList::default())
        else {
            panic!("the issues");
        };
        assert!(text.contains("volume_nearly_full") && text.contains("shop/data-db-0"));
        for number in ["94217", "98304", "958", "95"] {
            assert!(!text.contains(number), "{number} in {text}");
        }
    }
}
