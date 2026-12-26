//! In how long a volume is full (M22): what was gained over the last 24 hours, and when that is
//! no answer. Pure: the points come from [`super::volumes`].

use kd_api::UnixMillis;
use kd_api::time::DurationMillis;
use kd_api::volume_usage::{Forecast, VolumeLimit};

/// The time between two points.
pub const HOUR_MS: DurationMillis = 60 * 60_000;

/// The least time measured that says something.
const LEAST_MS: DurationMillis = 6 * HOUR_MS;

/// The least points in it: a Prometheus that was down in between measured nothing.
const LEAST_POINTS: usize = 6;

/// A fall of one part in so many of the whole, between two points, is a clean-up.
const CLEAN_UP_PART: f64 = 20.0;

/// No date is given further than this.
const FURTHEST_HOURS: f64 = 30.0 * 24.0;

/// In how long `total` is full, from what was used at each point of the last 24 hours, the
/// oldest first. The last point is the present. `None` without a point or a size.
pub fn forecast(points: &[(UnixMillis, f64)], total: f64, limit: VolumeLimit) -> Option<Forecast> {
    let (_, now) = *points.last()?;
    if total <= 0.0 {
        return None;
    }
    let left = total - now;
    if left <= 0.0 {
        return Some(Forecast::Full { limit });
    }
    let (points, since) = since_clean_up(points, total);
    let (first, last) = (points.first()?, points.last()?);
    let time = last.0 - first.0;
    if time < LEAST_MS || points.len() < LEAST_POINTS {
        return Some(Forecast::TooSoon { since });
    }
    let gained = last.1 - first.1;
    let hours = left / gained * (time as f64 / HOUR_MS as f64);
    let strays = strays(points);
    // Nothing gained, or so little: only the swings say something.
    if gained <= 0.0 || hours > FURTHEST_HOURS {
        return Some(if strays > left / 2.0 {
            Forecast::Uneven
        } else if gained > 0.0 {
            Forecast::Later
        } else {
            Forecast::Steady
        });
    }
    if strays > gained / 2.0 || largest_leap(points) > gained / 2.0 {
        return Some(Forecast::Uneven);
    }
    Some(Forecast::In {
        // At most a month: it fits.
        hours: hours.round() as u32,
        limit,
        since,
    })
}

/// The points since the only clean-up, with its time; all of them when there was none, or
/// several. Falls that follow each other are one clean-up.
fn since_clean_up(
    points: &[(UnixMillis, f64)],
    total: f64,
) -> (&[(UnixMillis, f64)], Option<UnixMillis>) {
    let falls: Vec<usize> = points
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0].1 - pair[1].1 >= total / CLEAN_UP_PART)
        .map(|(index, _)| index + 1)
        .collect();
    let (Some(first), Some(last)) = (falls.first(), falls.last()) else {
        return (points, None);
    };
    if last - first + 1 > falls.len() {
        return (points, None);
    }
    let kept = &points[*last..];
    (kept, kept.first().map(|(at, _)| *at))
}

/// How far the curve goes from the straight line between its two ends.
fn strays(points: &[(UnixMillis, f64)]) -> f64 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    let time = (last.0 - first.0).max(1) as f64;
    points
        .iter()
        .map(|(at, used)| {
            let straight = first.1 + (last.1 - first.1) * (at - first.0) as f64 / time;
            (used - straight).abs()
        })
        .fold(0.0, f64::max)
}

/// The most gained in a single hour. Over a hole, nobody knows how fast it went.
fn largest_leap(points: &[(UnixMillis, f64)]) -> f64 {
    points
        .windows(2)
        .filter(|pair| pair[1].0 - pair[0].0 <= HOUR_MS)
        .map(|pair| pair[1].1 - pair[0].1)
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: UnixMillis = 1_800_000_000_000;

    /// One point an hour, the last one now.
    fn curve(used: &[f64]) -> Vec<(UnixMillis, f64)> {
        let start = NOW - (used.len() as i64 - 1) * HOUR_MS;
        used.iter()
            .enumerate()
            .map(|(hour, used)| (start + hour as i64 * HOUR_MS, *used))
            .collect()
    }

    /// A whole day, `used` at each of its 25 points, on a volume of 100.
    fn day(used: impl Fn(f64) -> f64) -> Option<Forecast> {
        let points: Vec<f64> = (0..=24).map(|hour| used(f64::from(hour))).collect();
        of(&points)
    }

    fn of(used: &[f64]) -> Option<Forecast> {
        forecast(&curve(used), 100.0, VolumeLimit::Bytes)
    }

    fn within(hours: u32) -> Option<Forecast> {
        Some(Forecast::In {
            hours,
            limit: VolumeLimit::Bytes,
            since: None,
        })
    }

    #[test]
    fn a_steady_growth_gives_the_time_left() {
        // 10 in a day, 30 left.
        assert_eq!(day(|hour| 60.0 + hour * 10.0 / 24.0), within(72));
        // 24 in a day, 3 left.
        assert_eq!(day(|hour| 73.0 + hour), within(3));
        // Less than half an hour.
        assert_eq!(day(|hour| 27.6 + hour * 3.0), within(0));
    }

    #[test]
    fn a_growth_that_breathes_a_little_is_still_one() {
        let breath = |hour: f64| if hour % 2.0 == 0.0 { 0.0 } else { 1.5 };
        assert_eq!(
            day(|hour| 60.0 + hour * 10.0 / 24.0 + breath(hour)),
            within(72)
        );
        // Written at night only, over three hours: what was gained in a day is the pace.
        let night = |hour: f64| 60.0 + (hour - 10.0).clamp(0.0, 3.0) * 4.0;
        assert_eq!(day(night), within(56));
    }

    #[test]
    fn a_volume_that_does_not_grow_has_no_date() {
        assert_eq!(day(|_| 95.0), Some(Forecast::Steady));
        assert_eq!(day(|hour| 95.0 - hour / 10.0), Some(Forecast::Steady));
        // 1 in a day, 50 left.
        assert_eq!(day(|hour| 49.0 + hour / 24.0), Some(Forecast::Later));
        // 2 in a day, 50 left: 25 days.
        assert_eq!(day(|hour| 48.0 + hour / 12.0), within(600));
    }

    #[test]
    fn a_leap_gives_no_date() {
        // A restore at ten, and nothing before nor after.
        let restore = |hour: f64| if hour < 10.0 { 20.0 } else { 60.0 };
        assert_eq!(day(restore), Some(Forecast::Uneven));
        // In the last hour.
        let import = |hour: f64| if hour < 24.0 { 20.0 } else { 60.0 };
        assert_eq!(day(import), Some(Forecast::Uneven));
        // Files that come and go, and nearly fill it each time.
        let batch = |hour: f64| if hour % 6.0 < 3.0 { 50.0 } else { 53.0 };
        assert_eq!(day(batch), Some(Forecast::Steady));
        let batch = |hour: f64| if hour % 6.0 == 3.0 { 97.0 } else { 50.0 };
        assert_eq!(day(batch), Some(Forecast::Uneven));
    }

    #[test]
    fn one_clean_up_starts_the_count_again() {
        // Cleaned at hour 12, then 2 an hour.
        let cleaned = |hour: f64| {
            if hour < 12.0 {
                70.0 + hour
            } else {
                40.0 + (hour - 12.0) * 2.0
            }
        };
        let since = Some(NOW - 12 * HOUR_MS);
        assert_eq!(
            day(cleaned),
            Some(Forecast::In {
                hours: 18,
                limit: VolumeLimit::Bytes,
                since,
            })
        );
        // Over three hours: it is the same one.
        let slowly = |hour: f64| match hour {
            hour if hour < 10.0 => 90.0,
            hour if hour < 12.0 => 90.0 - (hour - 9.0) * 15.0,
            _ => cleaned(hour),
        };
        assert_eq!(day(slowly), day(cleaned));
        // Too close to the present.
        let now = |hour: f64| {
            if hour < 20.0 {
                70.0 + hour
            } else {
                40.0 + hour
            }
        };
        assert_eq!(
            day(now),
            Some(Forecast::TooSoon {
                since: Some(NOW - 4 * HOUR_MS),
            })
        );
    }

    #[test]
    fn a_volume_cleaned_again_and_again_is_seen_whole() {
        // Up by 2 an hour, down by 10 every six: 2 more each time.
        let used = |hour: f64| 50.0 + hour * 2.0 - (hour / 6.0).floor() * 10.0;
        assert_eq!(day(used), Some(Forecast::Uneven));
        // Down by as much as it went up.
        let used = |hour: f64| 50.0 + hour * 2.0 - (hour / 6.0).floor() * 12.0;
        assert_eq!(day(used), Some(Forecast::Steady));
    }

    #[test]
    fn a_small_fall_is_not_a_clean_up() {
        let used = |hour: f64| 60.0 + hour - if hour < 12.0 { 0.0 } else { 4.9 };
        assert!(matches!(day(used), Some(Forecast::In { since: None, .. })));
    }

    #[test]
    fn a_volume_just_mounted_has_no_date() {
        let few: Vec<f64> = (0..6).map(|hour| 50.0 + f64::from(hour)).collect();
        assert_eq!(of(&few), Some(Forecast::TooSoon { since: None }));
        let enough: Vec<f64> = (0..7).map(|hour| 50.0 + f64::from(hour)).collect();
        assert_eq!(of(&enough), within(44));
        assert_eq!(of(&[50.0]), Some(Forecast::TooSoon { since: None }));
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn a_hole_is_neither_a_leap_nor_a_measure() {
        let whole = curve(
            &(0..=24)
                .map(|hour| 60.0 + f64::from(hour))
                .collect::<Vec<_>>(),
        );
        let of = |keep: &dyn Fn(usize) -> bool| {
            let points: Vec<_> = whole
                .iter()
                .enumerate()
                .filter(|(hour, _)| keep(*hour))
                .map(|(_, point)| *point)
                .collect();
            forecast(&points, 100.0, VolumeLimit::Bytes)
        };
        // The Prometheus was down for 14 hours.
        assert_eq!(of(&|hour| !(4..18).contains(&hour)), within(16));
        // Only four points in a day.
        assert_eq!(
            of(&|hour| hour % 8 == 0),
            Some(Forecast::TooSoon { since: None })
        );
    }

    #[test]
    fn nothing_left_is_full() {
        let full = Some(Forecast::Full {
            limit: VolumeLimit::Bytes,
        });
        assert_eq!(of(&[100.0]), full);
        assert_eq!(day(|hour| 80.0 + hour), full);
        assert_eq!(forecast(&curve(&[1.0]), 0.0, VolumeLimit::Bytes), None);
    }
}
