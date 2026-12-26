//! Numbers, times and ages (24 h times, relative Age), in the format of a locale.
//!
//! Every function here is pure: the locale, the time zone and `now` are always given by
//! the caller, so the same inputs give the same text on every machine. The rules of each
//! locale (separators, date patterns) are in [`Locale`].

use jiff::Timestamp;
use jiff::tz::TimeZone;
use kd_api::UnixMillis;

use crate::Locale;

/// Formats a count with the thousands separators of `locale`: `50000` gives `"50,000"`
/// in English, `"50 000"` (no-break space) in French, `"50.000"` in German. Spanish
/// leaves 4-digit numbers whole (`"1234"`).
pub fn count(value: u64, locale: Locale) -> String {
    let digits = value.to_string();
    if digits.len() < locale.grouping_min_digits() {
        return digits;
    }
    let separator = locale.thousands_separator();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3 * 2);
    for (index, digit) in digits.chars().enumerate() {
        let remaining = digits.len() - index;
        if index > 0 && remaining.is_multiple_of(3) {
            text.push(separator);
        }
        text.push(digit);
    }
    text
}

/// Formats a count in a short form for headers: `999`, `1.2k` (`1,2k` with a decimal
/// comma), `12k`, `50k`, `1.5M`.
///
/// One decimal (with the decimal separator of `locale`) below 10 units of the suffix,
/// none above; the value is rounded down, so `12 999` reads `12k` and never overstates
/// progress.
pub fn compact_count(value: u64, locale: Locale) -> String {
    const THOUSAND: u64 = 1_000;
    const MILLION: u64 = 1_000_000;
    if value < THOUSAND {
        return value.to_string();
    }
    let (unit, suffix) = if value < MILLION {
        (THOUSAND, "k")
    } else {
        (MILLION, "M")
    };
    let whole = value / unit;
    if whole >= 10 {
        return format!("{whole}{suffix}");
    }
    let tenth = (value % unit) * 10 / unit;
    if tenth == 0 {
        format!("{whole}{suffix}")
    } else {
        format!("{whole}{}{tenth}{suffix}", locale.decimal_separator())
    }
}

/// A share in percent, without its sign: one decimal with the decimal separator of
/// `locale` (`"98,5"`, `"98.5"`), whole numbers without decimal (`"97"`, `"100"`, `"0"`).
/// A share just under 100 never reads 100: from 99.95 up to 100 excluded it reads
/// `"99,9"`. `value` is the share in percent (0 to 100); a value that is not finite
/// reads `"0"`.
pub fn percent(value: f64, locale: Locale) -> String {
    let value = if value.is_finite() { value } else { 0.0 };
    let separator = locale.decimal_separator();
    if (99.95..100.0).contains(&value) {
        return format!("99{separator}9");
    }
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}").replace('.', &separator.to_string())
    }
}

/// Age in the style of `kubectl get pods` (`HumanDuration` of k8s.io/apimachinery):
/// `45s`, `5m30s`, `12m`, `3h20m`, `12h`, `5d3h`, `120d`, `2y30d`.
///
/// `from` is the start (a creation time), `now` the current time. A start two seconds or
/// more in the future gives `"<invalid>"`, as kubectl does, in every locale.
pub fn age(from: UnixMillis, now: UnixMillis) -> String {
    human_duration(now - from)
}

/// The kubectl `HumanDuration` of a duration in milliseconds.
pub fn human_duration(millis: i64) -> String {
    // Truncated toward zero, as Go's `int(d.Seconds())`: -1.5 s still reads "0s".
    let seconds = millis / 1_000;
    if seconds < -1 {
        return "<invalid>".to_string();
    }
    if seconds < 0 {
        return "0s".to_string();
    }
    if seconds < 60 * 2 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 10 {
        return with_remainder(minutes, "m", seconds % 60, "s");
    }
    if minutes < 60 * 3 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 8 {
        return with_remainder(hours, "h", minutes % 60, "m");
    }
    if hours < 48 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if hours < 24 * 8 {
        return with_remainder(days, "d", hours % 24, "h");
    }
    if hours < 24 * 365 * 2 {
        return format!("{days}d");
    }
    let years = days / 365;
    if hours < 24 * 365 * 8 {
        return with_remainder(years, "y", days % 365, "d");
    }
    format!("{years}y")
}

/// `"5m"` when the remainder is zero, `"5m30s"` otherwise.
fn with_remainder(value: i64, unit: &str, remainder: i64, remainder_unit: &str) -> String {
    if remainder == 0 {
        format!("{value}{unit}")
    } else {
        format!("{value}{unit}{remainder}{remainder_unit}")
    }
}

/// Converts a timestamp to a zoned date and time, `None` when out of range.
fn zoned(at: UnixMillis, time_zone: &TimeZone) -> Option<jiff::Zoned> {
    Timestamp::from_millisecond(at)
        .ok()
        .map(|timestamp| timestamp.to_zoned(time_zone.clone()))
}

/// `"18:31"`: the 24 h time of `at` in `time_zone`. An out of range time gives `"--:--"`.
pub fn time_hm(at: UnixMillis, time_zone: &TimeZone) -> String {
    zoned(at, time_zone).map_or_else(
        || "--:--".to_string(),
        |zoned| zoned.strftime("%H:%M").to_string(),
    )
}

/// `"18:31:09"`: [`time_hm`] with the seconds.
pub fn time_hms(at: UnixMillis, time_zone: &TimeZone) -> String {
    zoned(at, time_zone).map_or_else(
        || "--:--:--".to_string(),
        |zoned| zoned.strftime("%H:%M:%S").to_string(),
    )
}

/// The minute of the day of `at` in `time_zone`, 0 to 1439. An out of range time gives 0
/// (midnight).
pub fn minute_of_day(at: UnixMillis, time_zone: &TimeZone) -> u16 {
    zoned(at, time_zone).map_or(0, |zoned| {
        let minute = i32::from(zoned.hour()) * 60 + i32::from(zoned.minute());
        u16::try_from(minute).unwrap_or(0)
    })
}

/// `"2026-11-18T08:41:02.118Z"`: `at` in UTC as RFC 3339 with milliseconds, as
/// `kubectl logs --timestamps` writes a line (the downloaded logs). An out of range time
/// gives an empty string.
pub fn rfc3339_utc(at: UnixMillis) -> String {
    Timestamp::from_millisecond(at).map_or_else(
        |_| String::new(),
        |timestamp| timestamp.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
    )
}

/// `"20261118-084106"`: the date and time of `at` in `time_zone` for a file name (the
/// downloaded logs). An out of range time gives `"00000000-000000"`.
pub fn file_stamp(at: UnixMillis, time_zone: &TimeZone) -> String {
    zoned(at, time_zone).map_or_else(
        || "00000000-000000".to_string(),
        |zoned| zoned.strftime("%Y%m%d-%H%M%S").to_string(),
    )
}

/// `"2026-11-13 18:59"`: the whole date and the time of `at` in `time_zone`, the same in every
/// language (a text that is read far from the app, and later). An out of range time gives
/// `"--"`.
pub fn iso_date_time(at: UnixMillis, time_zone: &TimeZone) -> String {
    zoned(at, time_zone).map_or_else(
        || "--".to_string(),
        |zoned| zoned.strftime("%Y-%m-%d %H:%M").to_string(),
    )
}

/// `"UTC+1"`, `"UTC-3:30"`, `"UTC"`: how far `time_zone` is from UTC at the time `at`.
pub fn utc_offset(at: UnixMillis, time_zone: &TimeZone) -> String {
    let minutes = zoned(at, time_zone).map_or(0, |zoned| zoned.offset().seconds() / 60);
    let sign = if minutes < 0 { '-' } else { '+' };
    match (minutes.abs() / 60, minutes.abs() % 60) {
        (0, 0) => "UTC".to_string(),
        (hours, 0) => format!("UTC{sign}{hours}"),
        (hours, minutes) => format!("UTC{sign}{hours}:{minutes:02}"),
    }
}

/// The day and month of `at` in the pattern of `locale` (`"13/11"`, `"Nov 13"`,
/// `"13.11."`), with the year when it differs from the year of `now` (`"13/11/2025"`,
/// `"Nov 13, 2025"`, `"13.11.2025"`).
pub fn date_dm(at: UnixMillis, now: UnixMillis, time_zone: &TimeZone, locale: Locale) -> String {
    let (Some(at), Some(now)) = (zoned(at, time_zone), zoned(now, time_zone)) else {
        return "--/--".to_string();
    };
    if at.year() == now.year() {
        at.strftime(locale.day_month_pattern()).to_string()
    } else {
        at.strftime(locale.day_month_year_pattern()).to_string()
    }
}

/// `"18:31"` when `at` is the same local day as `now`, its date then its time otherwise
/// (`"13/11 18:31"`, `"Nov 13 18:31"`: a cache time shows its date when it is not today).
pub fn date_time(at: UnixMillis, now: UnixMillis, time_zone: &TimeZone, locale: Locale) -> String {
    if is_same_day(at, now, time_zone) {
        time_hm(at, time_zone)
    } else {
        format!(
            "{} {}",
            date_dm(at, now, time_zone, locale),
            time_hm(at, time_zone)
        )
    }
}

/// How many local calendar days lie between `at` and `now`: 0 the same day, 1 the day
/// before, negative when `at` is after `now`. `None` for a time out of range.
pub fn days_before(at: UnixMillis, now: UnixMillis, time_zone: &TimeZone) -> Option<i64> {
    let (at, now) = (zoned(at, time_zone)?, zoned(now, time_zone)?);
    let span = at.date().until(now.date()).ok()?;
    Some(i64::from(span.get_days()))
}

/// The local day of `at`: its weekday (1 is Monday), its month (1 to 12) and its day of the
/// month. `None` for a time out of range.
pub fn weekday_month_day(at: UnixMillis, time_zone: &TimeZone) -> Option<(usize, usize, u8)> {
    let at = zoned(at, time_zone)?;
    Some((
        usize::try_from(at.weekday().to_monday_one_offset()).ok()?,
        usize::try_from(at.month()).ok()?,
        u8::try_from(at.day()).ok()?,
    ))
}

/// Whether `at` and `now` fall on the same local day.
pub fn is_same_day(at: UnixMillis, now: UnixMillis, time_zone: &TimeZone) -> bool {
    match (zoned(at, time_zone), zoned(now, time_zone)) {
        (Some(at), Some(now)) => at.date() == now.date(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    #[test]
    fn file_stamps_are_sortable_local_times() {
        let paris = TimeZone::fixed(jiff::tz::offset(1));
        // 2026-11-18 08:41:06 UTC.
        let at = 1_794_991_266_000;
        assert_eq!(file_stamp(at, &TimeZone::UTC), "20261118-084106");
        assert_eq!(file_stamp(at, &paris), "20261118-094106");
        assert_eq!(rfc3339_utc(at + 118), "2026-11-18T08:41:06.118Z");
    }

    #[test]
    fn the_minute_of_the_day_is_the_one_of_the_shown_time() {
        let paris = TimeZone::fixed(jiff::tz::offset(1));
        // 2026-11-18 08:41:06 UTC, then the last minute of that day in Paris.
        let at = 1_794_991_266_000;
        assert_eq!(minute_of_day(at, &TimeZone::UTC), 8 * 60 + 41);
        assert_eq!(minute_of_day(at, &paris), 9 * 60 + 41);
        let last = at + (14 * 60 + 18) * MINUTE;
        assert_eq!(time_hm(last, &paris), "23:59");
        assert_eq!(minute_of_day(last, &paris), 1439);
        assert_eq!(minute_of_day(last + MINUTE, &paris), 0);
        assert_eq!(minute_of_day(i64::MAX, &paris), 0);
    }

    #[test]
    fn counts_use_no_break_space_thousands() {
        let fr = Locale::Fr;
        assert_eq!(count(0, fr), "0");
        assert_eq!(count(999, fr), "999");
        assert_eq!(count(12_000, fr), "12\u{a0}000");
        assert_eq!(count(1_234_567, fr), "1\u{a0}234\u{a0}567");
    }

    #[test]
    fn counts_use_the_separators_of_the_locale() {
        let cases = [
            (Locale::En, ["1,234", "12,345", "1,234,567"]),
            (
                Locale::Fr,
                ["1\u{a0}234", "12\u{a0}345", "1\u{a0}234\u{a0}567"],
            ),
            (Locale::Es, ["1234", "12.345", "1.234.567"]),
            (Locale::De, ["1.234", "12.345", "1.234.567"]),
            (Locale::Pt, ["1.234", "12.345", "1.234.567"]),
        ];
        for (locale, expected) in cases {
            let got = [1_234, 12_345, 1_234_567].map(|value| count(value, locale));
            assert_eq!(got, expected.map(str::to_string), "{locale}");
            assert_eq!(count(999, locale), "999", "{locale}");
            assert_eq!(count(0, locale), "0", "{locale}");
        }
    }

    #[test]
    fn compact_counts_round_down() {
        let fr = Locale::Fr;
        assert_eq!(compact_count(999, fr), "999");
        assert_eq!(compact_count(1_000, fr), "1k");
        assert_eq!(compact_count(1_250, fr), "1,2k");
        assert_eq!(compact_count(12_999, fr), "12k");
        assert_eq!(compact_count(50_000, fr), "50k");
        assert_eq!(compact_count(1_500_000, fr), "1,5M");
        for locale in Locale::ALL {
            let expected = if locale == Locale::En { "1.2k" } else { "1,2k" };
            assert_eq!(compact_count(1_200, locale), expected, "{locale}");
            assert_eq!(compact_count(12_000, locale), "12k", "{locale}");
        }
        assert_eq!(compact_count(1_500_000, Locale::En), "1.5M");
    }

    #[test]
    fn percents_keep_one_decimal_and_never_round_up_to_100() {
        let fr = Locale::Fr;
        assert_eq!(percent(49_268.0 * 100.0 / 50_000.0, fr), "98,5");
        assert_eq!(percent(224.0 * 100.0 / 231.0, fr), "97");
        assert_eq!(percent(499.0 * 100.0 / 500.0, fr), "99,8");
        assert_eq!(percent(49_999.0 * 100.0 / 50_000.0, fr), "99,9");
        assert_eq!(percent(100.0, fr), "100");
        assert_eq!(percent(0.0, fr), "0");
        assert_eq!(percent(f64::NAN, fr), "0");
        assert_eq!(percent(98.536, Locale::En), "98.5");
        assert_eq!(percent(99.96, Locale::En), "99.9");
        assert_eq!(percent(98.536, Locale::De), "98,5");
    }

    #[test]
    fn ages_follow_kubectl() {
        assert_eq!(human_duration(-5_000), "<invalid>");
        assert_eq!(human_duration(-500), "0s");
        assert_eq!(human_duration(-1_500), "0s");
        assert_eq!(human_duration(-2_000), "<invalid>");
        assert_eq!(human_duration(45_000), "45s");
        assert_eq!(human_duration(119_000), "119s");
        assert_eq!(human_duration(5 * MINUTE), "5m");
        assert_eq!(human_duration(5 * MINUTE + 30_000), "5m30s");
        assert_eq!(human_duration(12 * MINUTE), "12m");
        assert_eq!(human_duration(170 * MINUTE), "170m");
        assert_eq!(human_duration(3 * HOUR), "3h");
        assert_eq!(human_duration(3 * HOUR + 20 * MINUTE), "3h20m");
        assert_eq!(human_duration(12 * HOUR), "12h");
        assert_eq!(human_duration(5 * DAY), "5d");
        assert_eq!(human_duration(5 * DAY + 3 * HOUR), "5d3h");
        assert_eq!(human_duration(120 * DAY), "120d");
        assert_eq!(human_duration(2 * 365 * DAY + 30 * DAY), "2y30d");
        assert_eq!(human_duration(9 * 365 * DAY), "9y");
        assert_eq!(age(1_000, 1_000 + 3 * HOUR), "3h");
    }

    #[test]
    fn times_are_24_hour_and_dated_when_not_today() {
        let utc = TimeZone::UTC;
        // 2026-11-14T18:31:00Z
        let at = 1_794_681_060_000;
        let fr = Locale::Fr;
        assert_eq!(time_hm(at, &utc), "18:31");
        assert_eq!(date_time(at, at + HOUR, &utc, fr), "18:31");
        assert_eq!(date_time(at, at + DAY, &utc, fr), "14/11 18:31");
        assert_eq!(date_dm(at, at + 365 * DAY, &utc, fr), "14/11/2026");
        let paris = TimeZone::fixed(jiff::tz::offset(1));
        assert_eq!(time_hm(at, &paris), "19:31");
    }

    #[test]
    fn dates_follow_the_locale() {
        let utc = TimeZone::UTC;
        // 2026-11-04T18:31:00Z: a one-digit day shows the padding rules.
        let at = 1_793_817_060_000;
        let cases = [
            (Locale::En, "Nov 4", "Nov 4, 2026", "Nov 4 18:31"),
            (Locale::Fr, "04/11", "04/11/2026", "04/11 18:31"),
            (Locale::Es, "04/11", "04/11/2026", "04/11 18:31"),
            (Locale::De, "04.11.", "04.11.2026", "04.11. 18:31"),
            (Locale::Pt, "04/11", "04/11/2026", "04/11 18:31"),
        ];
        for (locale, day, other_year, dated) in cases {
            assert_eq!(date_dm(at, at + DAY, &utc, locale), day, "{locale}");
            assert_eq!(
                date_dm(at, at + 365 * DAY, &utc, locale),
                other_year,
                "{locale}"
            );
            assert_eq!(date_time(at, at + DAY, &utc, locale), dated, "{locale}");
            assert_eq!(date_time(at, at + HOUR, &utc, locale), "18:31", "{locale}");
        }
    }

    #[test]
    fn a_time_read_far_from_the_app_has_its_date_and_its_zone() {
        let at = 1_794_602_820_000;
        let zone = |minutes: i32| {
            TimeZone::fixed(jiff::tz::Offset::from_seconds(minutes * 60).expect("an offset"))
        };
        assert_eq!(iso_date_time(at, &zone(60)), "2026-11-13 21:47");
        assert_eq!(iso_date_time(i64::MAX, &zone(60)), "--");
        for (minutes, text) in [
            (0, "UTC"),
            (60, "UTC+1"),
            (330, "UTC+5:30"),
            (-210, "UTC-3:30"),
            (-600, "UTC-10"),
        ] {
            assert_eq!(utc_offset(at, &zone(minutes)), text);
        }
    }
}
