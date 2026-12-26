//! The past of the CPU and memory in the detail (M6 to M10 of `docs/behaviour.md`),
//! without drawing: which object has it, what the host was asked for, what it answered, and
//! the points of the charts. The drawing is [`crate::ui::usage`].
//!
//! - The past is there only once the user picked the Prometheus of the context
//!   ([`UiState::prometheus`]). Without one nothing here does anything.
//! - The host is asked while the charts show ([`due`]): the detail of a Pod, a Node or a
//!   workload, on its Overview tab. It is told when they are gone.
//! - A curve is what Prometheus kept, then the readings of metrics-server the app made since,
//!   put together as Prometheus does ([`Series::joined`]): the end of the curve is the
//!   present, as without Prometheus.

use kd_api::codes::{Code, Params};
use kd_api::detail::DetailTab;
use kd_api::overview::OverviewRange;
use kd_api::resources::ResourceId;
use kd_api::time::{DurationMillis, UnixMillis};
use kd_api::usage::{Resource, UsagePoint, UsageSnapshot};
use kd_api::usage_history::{HistoryPoint, HistoryState, PrometheusTarget, UsageHistory};
use kd_api::{Command, Event, Kind, ObjectKey};

use crate::keys::KeyInput;
use crate::state::UiState;

/// The kinds, beside the Pods, whose CPU and memory the charts show, and the claims, for how full
/// their volume was ([`crate::volume_usage`]).
const KINDS: [(&str, &str); 7] = [
    ("", "nodes"),
    ("apps", "deployments"),
    ("apps", "replicasets"),
    ("apps", "statefulsets"),
    ("apps", "daemonsets"),
    ("batch", "jobs"),
    ("", "persistentvolumeclaims"),
];

/// Whether the detail of `key` has charts that go back in time.
pub fn has_charts(key: &ObjectKey) -> bool {
    match key.kind {
        Kind::Pod => true,
        Kind::Resource(id) => KINDS
            .iter()
            .any(|(group, plural)| ResourceId::of(group, plural) == id),
        _ => false,
    }
}

/// What the charts show: the object, its period and the Service it is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The Pod, the Node or the workload.
    pub key: ObjectKey,
    /// The period.
    pub range: OverviewRange,
    /// The Prometheus of the context.
    pub prometheus: PrometheusTarget,
}

/// What the charts of `ui` show now, `None` when they do not show or have no past.
pub fn shown(ui: &UiState) -> Option<Asked> {
    let prometheus = ui.prometheus.clone()?;
    let detail = ui.detail.as_ref()?;
    (detail.tab == DetailTab::Overview && detail.due.is_none() && has_charts(&detail.key)).then(
        || Asked {
            key: detail.key.clone(),
            range: ui.usage_range,
            prometheus,
        },
    )
}

/// The command to send when the host was last asked for `sent` (with the context generation
/// of the time) and `wanted` shows: nothing while it is the same.
pub fn due(
    sent: Option<&(u64, Asked)>,
    context_gen: u64,
    wanted: Option<&Asked>,
) -> Option<Command> {
    match (sent, wanted) {
        (Some((generation, sent)), Some(wanted))
            if *generation == context_gen && sent == wanted =>
        {
            None
        }
        (_, Some(wanted)) => Some(Command::ShowUsageHistory {
            key: wanted.key.clone(),
            range: wanted.range,
            prometheus: wanted.prometheus.clone(),
        }),
        // The host of another context was never asked.
        (Some((generation, _)), None) if *generation == context_gen => {
            Some(Command::HideUsageHistory)
        }
        (_, None) => None,
    }
}

/// Picks the period of the charts (a click, or `1` `2` `3`). The reading marked belongs to
/// the period before.
pub fn set_range(ui: &mut UiState, range: OverviewRange) {
    if ui.usage_range != range {
        ui.usage_range = range;
        if let Some(detail) = ui.detail.as_mut() {
            detail.usage.mark = None;
        }
    }
}

/// The period of a digit pressed over the charts, `None` where they have none.
pub fn range_of(ui: &UiState, input: &KeyInput) -> Option<OverviewRange> {
    shown(ui)?;
    crate::overview::range_of(input)
}

/// What the host answered for an object and a period.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryData {
    /// The object.
    pub key: ObjectKey,
    /// The period.
    pub range: OverviewRange,
    /// The last curves read. A read that fails after them keeps them.
    pub read: Option<UsageHistory>,
    /// Why the last read failed.
    pub failed: Option<(Code, Params)>,
}

/// Keeps what `event` says ([`Event::UsageHistoryUpdated`]).
pub fn apply(data: &mut Option<HistoryData>, event: Event) {
    let Event::UsageHistoryUpdated {
        key,
        range,
        history,
    } = event
    else {
        return;
    };
    let before = data
        .take()
        .filter(|data| data.key == key && data.range == range)
        .and_then(|data| data.read);
    let (read, failed) = match history {
        HistoryState::Reading => (before, None),
        HistoryState::Read { history } => (Some(history), None),
        HistoryState::Failed { code, params } => (before, Some((code, params))),
    };
    *data = Some(HistoryData {
        key,
        range,
        read,
        failed,
    });
}

/// The points of the two charts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Series {
    /// The points, the oldest first.
    pub points: Vec<HistoryPoint>,
    /// The last point Prometheus gave, and the time between two of its points.
    past: Option<(UnixMillis, DurationMillis)>,
    /// The time between two readings of metrics-server.
    every: DurationMillis,
}

impl Series {
    /// The readings of metrics-server alone.
    pub fn live(readings: &[UsagePoint], snapshot: &UsageSnapshot) -> Series {
        Series {
            points: readings.iter().map(point).collect(),
            past: None,
            every: snapshot.every,
        }
    }

    /// What Prometheus kept from `from` on, then the readings made after its last point,
    /// `step` by `step`: the mean of the CPU and the highest of the memory, or one reading
    /// would stand beside the means of whole hours. A curve that does not measure the same
    /// thing ([`UsageHistory::containers_only`]) stays alone.
    pub fn joined(
        history: Option<&UsageHistory>,
        from: UnixMillis,
        step: DurationMillis,
        readings: &[UsagePoint],
        snapshot: &UsageSnapshot,
    ) -> Series {
        let kept = history.map_or(&[][..], |history| &history.points);
        let mut points: Vec<HistoryPoint> = kept
            .iter()
            .filter(|point| point.at >= from)
            .copied()
            .collect();
        let past = history.zip(points.last().map(|last| last.at));
        let alone = history.is_some_and(|history| history.containers_only);
        if !alone {
            let last = past.map_or(from, |(_, last)| last);
            let since: Vec<UsagePoint> = readings
                .iter()
                .filter(|reading| reading.at > last)
                .copied()
                .collect();
            let step = step.max(1);
            points.extend(
                since
                    .chunk_by(|one, next| (one.at - last - 1) / step == (next.at - last - 1) / step)
                    .filter_map(gathered),
            );
        }
        Series {
            points,
            past: past.map(|(history, last)| (last, history.step)),
            every: snapshot.every,
        }
    }

    /// Whether nothing was measured between two points that follow each other.
    pub fn is_hole(&self, first: UnixMillis, second: UnixMillis) -> bool {
        let longest = match self.past {
            // Two points of Prometheus: its points stand at regular times.
            Some((last, step)) if second <= last => step * 3 / 2,
            // The first reading after them: Prometheus answers up to its last whole step.
            Some((last, step)) if first <= last => (step * 5 / 2).max(self.every * 5 / 2),
            // Two of its own readings, or two steps of them.
            Some((_, step)) => step.max(self.every) * 5 / 2,
            None => self.every.max(1) * 5 / 2,
        };
        second - first > longest
    }

    /// The points of `resource` where it was measured.
    pub fn values(&self, resource: Resource) -> Vec<(UnixMillis, u32)> {
        self.points
            .iter()
            .filter_map(|point| Some((point.at, point.of(resource)?)))
            .collect()
    }
}

/// The readings of one step as one point, at the time of the last.
fn gathered(readings: &[UsagePoint]) -> Option<HistoryPoint> {
    let last = readings.last()?;
    let sum: u64 = readings
        .iter()
        .map(|reading| u64::from(reading.used.cpu_milli))
        .sum();
    let mean = sum / readings.len() as u64;
    Some(HistoryPoint {
        at: last.at,
        cpu_milli: u32::try_from(mean).ok(),
        memory_mib: readings.iter().map(|reading| reading.used.memory_mib).max(),
    })
}

fn point(reading: &UsagePoint) -> HistoryPoint {
    HistoryPoint {
        at: reading.at,
        cpu_milli: Some(reading.used.cpu_milli),
        memory_mib: Some(reading.used.memory_mib),
    }
}

/// The marks of the time axis of `range` between `from` and `to`: every quarter of an hour,
/// every six hours, every day, on the clock of the user (`minute_of_day`).
pub fn ticks(
    range: OverviewRange,
    from: UnixMillis,
    to: UnixMillis,
    minute_of_day: impl Fn(UnixMillis) -> u16,
) -> Vec<UnixMillis> {
    // Every time zone is a whole number of quarters of an hour away from UTC.
    const QUARTER: i64 = 15 * 60_000;
    let every: u16 = match range {
        OverviewRange::Hour => 15,
        OverviewRange::Day => 6 * 60,
        OverviewRange::Week => 24 * 60,
    };
    let first = from.div_euclid(QUARTER) + 1;
    (first..=to.div_euclid(QUARTER))
        .map(|quarter| quarter * QUARTER)
        .filter(|at| minute_of_day(*at).is_multiple_of(every))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::usage::Amount;

    const MINUTE: i64 = 60_000;

    fn kept(at: i64) -> HistoryPoint {
        HistoryPoint {
            at: at * MINUTE,
            cpu_milli: Some(100),
            memory_mib: Some(200),
        }
    }

    fn reading(at: i64) -> UsagePoint {
        used(at, 1)
    }

    fn used(at: i64, amount: u32) -> UsagePoint {
        UsagePoint {
            at,
            used: Amount {
                cpu_milli: amount,
                memory_mib: amount,
            },
        }
    }

    fn history(points: Vec<HistoryPoint>) -> UsageHistory {
        UsageHistory {
            points,
            step: MINUTE,
            containers_only: false,
            volume: Vec::new(),
        }
    }

    fn snapshot() -> UsageSnapshot {
        UsageSnapshot {
            every: 30_000,
            ..UsageSnapshot::default()
        }
    }

    #[test]
    fn the_readings_of_the_app_follow_what_prometheus_kept() {
        let kept = history(vec![kept(1), kept(2), kept(3)]);
        let readings = [
            used(170_000, 90),
            used(200_000, 10),
            used(230_000, 30),
            used(260_000, 50),
        ];
        let join = |kept: &UsageHistory| {
            Series::joined(Some(kept), 2 * MINUTE, MINUTE, &readings, &snapshot())
        };
        let series = join(&kept);
        let times: Vec<i64> = series.points.iter().map(|point| point.at).collect();
        assert_eq!(times, [120_000, 180_000, 230_000, 260_000]);
        // One minute of readings: the mean of the CPU, the highest of the memory.
        let minute = series.points[2];
        assert_eq!((minute.cpu_milli, minute.memory_mib), (Some(20), Some(30)));
        assert!(!series.is_hole(120_000, 180_000));
        assert!(!series.is_hole(180_000, 230_000));

        // The total of the containers of a Node is not what metrics-server measures.
        let alone = UsageHistory {
            containers_only: true,
            volume: Vec::new(),
            ..kept
        };
        assert_eq!(join(&alone).points.len(), 2);
    }

    #[test]
    fn a_missing_point_is_a_hole() {
        let kept = history(vec![kept(1), kept(3)]);
        let late = [reading(9 * MINUTE)];
        let series = Series::joined(Some(&kept), 0, MINUTE, &late, &snapshot());
        assert!(series.is_hole(MINUTE, 3 * MINUTE), "one point is missing");
        assert!(
            series.is_hole(3 * MINUTE, 9 * MINUTE),
            "the app just opened"
        );
        let live = Series::live(&[], &snapshot());
        assert!(!live.is_hole(0, 75_000));
        assert!(live.is_hole(0, 75_001));
    }

    #[test]
    fn an_answer_for_the_same_charts_keeps_their_curves_when_it_fails() {
        let key = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let event = |range, history| Event::UsageHistoryUpdated {
            key: key.clone(),
            range,
            history,
        };
        let failed = || HistoryState::Failed {
            code: Code::WatchUnreachable,
            params: Params::default(),
        };
        let mut data = None;
        apply(&mut data, event(OverviewRange::Hour, HistoryState::Reading));
        assert_eq!(data.as_ref().and_then(|data| data.read.clone()), None);
        let read = HistoryState::Read {
            history: history(vec![kept(1)]),
        };
        apply(&mut data, event(OverviewRange::Hour, read));
        apply(&mut data, event(OverviewRange::Hour, failed()));
        let held = data.clone().expect("an answer");
        assert!(held.read.is_some() && held.failed.is_some());
        // Another period starts from nothing.
        apply(&mut data, event(OverviewRange::Day, failed()));
        assert!(data.expect("an answer").read.is_none());
    }

    #[test]
    fn the_axis_is_marked_on_the_clock_of_the_user() {
        const HOUR: i64 = 60 * MINUTE;
        // Half past five from UTC, as in India.
        let clock = |at: i64| (((at / MINUTE) + 330) % 1_440) as u16;
        let day = ticks(OverviewRange::Day, 0, 24 * HOUR, clock);
        assert_eq!(
            day,
            [30 * MINUTE, 390 * MINUTE, 750 * MINUTE, 1_110 * MINUTE]
        );
        assert_eq!(ticks(OverviewRange::Week, 0, 7 * 24 * HOUR, clock).len(), 7);
        assert_eq!(ticks(OverviewRange::Hour, 1, HOUR, clock).len(), 4);
    }
}
