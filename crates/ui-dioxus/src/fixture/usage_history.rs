//! What a Prometheus would have kept of the objects of the other fixtures: working days and
//! quiet nights, a memory that climbs until a restart, and a hole where Prometheus was down
//! ([`remember`]).

use kd_api::overview::OverviewRange;
use kd_api::usage::Usage;
use kd_api::usage_history::{HistoryPoint, PrometheusTarget, UsageHistory, step_ms};
use kd_api::{ObjectKey, UnixMillis};

use super::NOW;
use crate::source::Fixture;
use crate::state::UiState;
use crate::usage_history::HistoryData;

const HOUR: i64 = 60 * 60_000;

/// The Prometheus of the fixtures.
pub fn prometheus() -> PrometheusTarget {
    PrometheusTarget {
        namespace: "monitoring".to_string(),
        service: "prometheus-operated".to_string(),
        port: "9090".to_string(),
        path: String::new(),
    }
}

/// Picks a Prometheus and shows `range` of the object open in `ui`, as it used `now` at the
/// end; `since` is when the object was created.
pub fn remember(
    fixture: &mut Fixture,
    ui: &mut UiState,
    range: OverviewRange,
    now: &Usage,
    since: UnixMillis,
) {
    let key = ui.detail.as_ref().map(|detail| detail.key.clone());
    ui.prometheus = Some(prometheus());
    ui.usage_range = range;
    if let Some(key) = key {
        fixture.data.usage_history = Some(history_of(key, range, now, since));
    }
}

fn history_of(key: ObjectKey, range: OverviewRange, now: &Usage, since: UnixMillis) -> HistoryData {
    let step = step_ms(range);
    let last = NOW - NOW.rem_euclid(step);
    let first = last - range.span_ms();
    let cpu = f64::from(now.meters.cpu.used.unwrap_or(200));
    let memory = f64::from(now.meters.memory.used.unwrap_or(500));
    let points = (0..=range.span_ms() / step)
        .map(|index| first + index * step)
        .filter(|at| *at >= since && !is_down(range, NOW - at))
        .map(|at| {
            let ago = (NOW - at) as f64 / HOUR as f64;
            HistoryPoint {
                at,
                cpu_milli: Some((cpu * load(ago)) as u32),
                memory_mib: Some((memory * filled(ago)) as u32),
            }
        })
        .collect();
    HistoryData {
        key,
        range,
        read: Some(UsageHistory {
            points,
            step,
            containers_only: false,
            volume: Vec::new(),
        }),
        failed: None,
    }
}

/// When Prometheus itself was down.
fn is_down(range: OverviewRange, ago: i64) -> bool {
    match range {
        OverviewRange::Hour => (31 * 60_000..38 * 60_000).contains(&ago),
        OverviewRange::Day => (15 * HOUR..16 * HOUR + HOUR / 2).contains(&ago),
        OverviewRange::Week => (64 * HOUR..71 * HOUR).contains(&ago),
    }
}

/// The CPU `ago` hours ago, against now: high in the day, low at night, never smooth.
fn load(ago: f64) -> f64 {
    let day = ((ago / 24.0) * std::f64::consts::TAU + 0.6).cos();
    let noise = (ago * 7.3).sin() * 0.11
        + (ago * 23.1).sin() * 0.08
        + (ago * 61.7).sin() * 0.06
        + (ago * 211.0).sin() * 0.05;
    let edge = (1.0 + 0.55 * day) / (1.0 + 0.55 * 0.6_f64.cos());
    (edge + noise * (1.0 - (-ago * 4.0).exp())).max(0.05)
}

/// The memory `ago` hours ago, against now: it climbs, and falls at each restart.
fn filled(ago: f64) -> f64 {
    // The last restart was thirty hours ago, the ones before every fifty hours.
    let age = if ago < 30.0 {
        30.0 - ago
    } else {
        50.0 - (ago - 30.0).rem_euclid(50.0)
    };
    let climbed = 0.62 + 0.38 * (age / 30.0).powf(0.8);
    climbed + (ago * 9.1).sin() * 0.012
}
