//! Time representation used across the API.

/// A point in time, as milliseconds since the Unix epoch (UTC).
///
/// Every timestamp of the API uses this type, so that the JSON form is a plain integer
/// and no time crate leaks into the UI crates. The core converts RFC 3339 strings from the
/// cluster into this form at decoding time.
pub type UnixMillis = i64;

/// A duration in milliseconds (for example a `refreshInterval`).
pub type DurationMillis = i64;

/// Whether what was last done at `last` is due again at `now`, `interval` later. A clock set back
/// before `last` makes it due too: it would otherwise wait until the clock is there again.
pub fn is_due(last: Option<UnixMillis>, now: UnixMillis, interval: DurationMillis) -> bool {
    last.is_none_or(|last| now < last || now - last >= interval)
}

/// Whether the time `at`, set at most `longest` ahead, has come at `now`. Further ahead than that,
/// the clock was set back: it has come too, for it would otherwise wait until the clock is there
/// again.
pub fn has_come(at: UnixMillis, now: UnixMillis, longest: DurationMillis) -> bool {
    now >= at || at - now > longest
}

/// A duration in milliseconds as kubectl writes it (`HumanDuration` of k8s.io/apimachinery):
/// `45s`, `5m30s`, `5m`, `3h20m`, `12h`, `5d3h`, `120d`, `2y30d`. Two seconds or more under zero
/// give `<invalid>`.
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

/// A duration that somebody wrote in a manifest (a refresh interval, a pause, a timeout), in its
/// largest whole units, nothing rounded: `1h`, `1h30m`, `1m30s` for `90s`, `1d` for `24h`.
/// [`human_duration`] is for the ages, which `kubectl` rounds and calls `60m` until three hours.
pub fn chosen_duration(millis: DurationMillis) -> String {
    let mut seconds = millis.max(0) / 1_000;
    let mut text = String::new();
    for (unit, name) in [(86_400, "d"), (3_600, "h"), (60, "m"), (1, "s")] {
        if seconds >= unit {
            text.push_str(&format!("{}{name}", seconds / unit));
            seconds %= unit;
        }
    }
    if text.is_empty() {
        text.push_str("0s");
    }
    text
}

/// `"5m"` when the remainder is zero, `"5m30s"` otherwise.
fn with_remainder(value: i64, unit: &str, remainder: i64, remainder_unit: &str) -> String {
    if remainder == 0 {
        format!("{value}{unit}")
    } else {
        format!("{value}{unit}{remainder}{remainder_unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    #[test]
    fn a_clock_set_back_makes_everything_due() {
        assert!(is_due(None, 0, MINUTE));
        assert!(!is_due(Some(HOUR), HOUR + MINUTE - 1, MINUTE));
        assert!(is_due(Some(HOUR), HOUR + MINUTE, MINUTE));
        assert!(is_due(Some(HOUR), HOUR - 1, MINUTE));
    }

    #[test]
    fn a_clock_set_back_waits_for_nothing() {
        let at = HOUR + MINUTE;
        assert!(!has_come(at, HOUR, MINUTE));
        assert!(!has_come(at, at - 1, MINUTE));
        assert!(has_come(at, at, MINUTE));
        assert!(has_come(at, HOUR - 1, MINUTE));
        assert!(has_come(0, HOUR, MINUTE));
    }

    #[test]
    fn a_duration_somebody_wrote_keeps_its_units() {
        for (millis, text) in [
            (0, "0s"),
            (30_000, "30s"),
            (60_000, "1m"),
            (90_000, "1m30s"),
            (HOUR, "1h"),
            (90 * MINUTE, "1h30m"),
            (HOUR + 1_000, "1h1s"),
            (DAY, "1d"),
            (36 * HOUR, "1d12h"),
            (90 * DAY, "90d"),
        ] {
            assert_eq!(chosen_duration(millis), text);
        }
    }

    #[test]
    fn durations_follow_kubectl() {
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
    }
}
