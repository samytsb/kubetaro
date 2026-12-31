//! Which kinds the cluster serves, read on the `kd-io` thread: once when the session starts,
//! then when somebody asks ([`WhyRead`]), and again by itself after a failure.
//!
//! Nothing is watched for it: the CustomResourceDefinitions are read only while their own page
//! is open.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use kd_api::resources::KindList;
use kd_core::discovery::{build_kind_list, discover};
use kd_core::kinds::builtin_kinds;
use kd_core::live::ApiTransport;
use kd_core::overview::ServedCrds;
use kd_core::usage::MetricsServed;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::EngineInput;
use crate::kinds::{KindInput, WhyRead};

/// When the kinds are read after an object that defines some was created or deleted: the
/// cluster takes a moment to serve them, and more when an operator makes them.
const AFTER_A_CHANGE: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
];

/// Two refreshes of the user read them once.
const REFRESH_PAUSE: Duration = Duration::from_secs(30);

/// The wait after a first failure; it doubles after each next one.
const FIRST_RETRY: Duration = Duration::from_secs(2);

/// The longest wait after a failure.
const LONGEST_RETRY: Duration = Duration::from_secs(5 * 60);

/// When the kinds are read.
#[derive(Debug)]
struct Readings {
    /// The next ones, the soonest first.
    due: VecDeque<Instant>,
    /// When the last one was.
    last: Option<Instant>,
    /// How many failed in a row.
    failures: u32,
}

impl Readings {
    /// One is due at once.
    fn new(now: Instant) -> Self {
        Readings {
            due: VecDeque::from([now]),
            last: None,
            failures: 0,
        }
    }

    fn next(&self) -> Option<Instant> {
        self.due.front().copied()
    }

    fn ask(&mut self, why: WhyRead, now: Instant) {
        match why {
            WhyRead::Changed => {
                self.due = AFTER_A_CHANGE.into_iter().map(|wait| now + wait).collect();
            }
            WhyRead::Refreshed => {
                let rested = self
                    .last
                    .is_some_and(|last| now.duration_since(last) >= REFRESH_PAUSE);
                if rested && self.next().is_none_or(|next| next > now) {
                    self.due.push_front(now);
                }
            }
        }
    }

    /// The first one was read at `now`, or the cluster did not answer.
    fn done(&mut self, now: Instant, worked: bool) {
        self.due.pop_front();
        self.last = Some(now);
        if worked {
            self.failures = 0;
            return;
        }
        let wait = wait_after(self.failures);
        self.failures = self.failures.saturating_add(1);
        if self.due.is_empty() {
            self.due.push_back(now + wait);
        }
    }
}

/// The wait before a reading of discovery that failed is tried again, after `failures` others.
pub(super) fn wait_after(failures: u32) -> Duration {
    let wait = FIRST_RETRY.saturating_mul(2_u32.saturating_pow(failures));
    wait.min(LONGEST_RETRY)
}

/// Reads the kinds the cluster serves each time it is due, until it is aborted. What it finds
/// also tells the overview readings whether the Argo CD and cert-manager CRDs are `served`, and
/// whether metrics-server can be read (`metrics`).
///
/// A failure is told with the kinds read last; before the first ones, with the built-in kinds.
pub(super) async fn follow_kinds(
    transport: Arc<dyn ApiTransport>,
    inputs: Sender<EngineInput>,
    served: ServedCrds,
    metrics: watch::Sender<MetricsServed>,
    mut asks: mpsc::UnboundedReceiver<WhyRead>,
) {
    let mut readings = Readings::new(Instant::now());
    let mut known: Option<KindList> = None;
    loop {
        let due = async {
            match readings.next() {
                Some(next) => tokio::time::sleep_until(next).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            why = asks.recv() => {
                let Some(why) = why else { return };
                readings.ask(why, Instant::now());
                continue;
            }
            () = due => {}
        }
        let now = jiff::Timestamp::now().as_millisecond();
        let found = discover(&*transport).await;
        readings.done(Instant::now(), found.is_ok());
        let list = match found {
            Ok(resources) => {
                let list = build_kind_list(&resources, now);
                metrics.send_replace(MetricsServed::from_resources(&resources));
                served.note_kinds(&list.kinds);
                known = Some(list.clone());
                list
            }
            Err(code) => {
                tracing::info!(code = code.as_str(), "discovery failed");
                let last = known.clone().unwrap_or_else(|| {
                    metrics.send_replace(MetricsServed::Maybe);
                    KindList {
                        kinds: builtin_kinds(),
                        ..KindList::default()
                    }
                });
                KindList {
                    failure: Some(code),
                    ..last
                }
            }
        };
        let _ = inputs.send(EngineInput::Kinds(KindInput::Kinds(list)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seconds after `start` at which the kinds are read, when each reading works or not as
    /// `worked` says, until nothing is due or `worked` ends.
    fn read_at(readings: &mut Readings, start: Instant, worked: &[bool]) -> Vec<u64> {
        let mut at = Vec::new();
        for worked in worked {
            let Some(next) = readings.next() else { break };
            at.push(next.duration_since(start).as_secs());
            readings.done(next, *worked);
        }
        at
    }

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn a_failure_is_tried_again_with_a_growing_wait() {
        let start = Instant::now();
        let mut readings = Readings::new(start);
        assert_eq!(
            read_at(&mut readings, start, &[false; 11]),
            [0, 2, 6, 14, 30, 62, 126, 254, 510, 810, 1_110]
        );
        assert_eq!(read_at(&mut readings, start, &[true; 5]), [1_410]);
        assert_eq!(readings.next(), None);
    }

    #[test]
    fn a_change_is_followed_for_30_seconds() {
        let start = Instant::now();
        let mut readings = Readings::new(start);
        read_at(&mut readings, start, &[true]);
        readings.ask(WhyRead::Changed, after(start, 100));
        assert_eq!(read_at(&mut readings, start, &[true; 2]), [101, 105]);
        // Another one starts it over. A failure is tried again with the rest.
        readings.ask(WhyRead::Changed, after(start, 110));
        assert_eq!(
            read_at(&mut readings, start, &[true, false, true, true, true]),
            [111, 115, 125, 140]
        );
        assert_eq!(readings.next(), None);
    }

    #[test]
    fn a_refresh_reads_them_once_every_30_seconds() {
        let start = Instant::now();
        let mut readings = Readings::new(start);
        // The first reading is still on its way.
        readings.ask(WhyRead::Refreshed, start);
        assert_eq!(read_at(&mut readings, start, &[true; 3]), [0]);
        readings.ask(WhyRead::Refreshed, after(start, 29));
        assert_eq!(readings.next(), None);
        for _ in 0..3 {
            readings.ask(WhyRead::Refreshed, after(start, 30));
        }
        assert_eq!(read_at(&mut readings, start, &[true; 3]), [30]);
    }
}
