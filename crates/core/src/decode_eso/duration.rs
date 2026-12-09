//! Go durations, as ESO writes `refreshInterval` (a Kubernetes `metav1.Duration`).
//!
//! The format is the one of Go `time.ParseDuration`: an optional sign, then one or more
//! `<number><unit>` components (`1h`, `1h30m`, `1.5h`, `250ms`), or the bare text `0`.
//! Units: `ns`, `us` (also `µs` and `μs`), `ms`, `s`, `m`, `h`.

/// Nanoseconds in one unit of each Go duration suffix.
const UNITS: [(&str, u128); 8] = [
    ("ns", 1),
    ("us", 1_000),
    // U+00B5 MICRO SIGN.
    ("\u{b5}s", 1_000),
    // U+03BC GREEK SMALL LETTER MU.
    ("\u{3bc}s", 1_000),
    ("ms", 1_000_000),
    ("s", 1_000_000_000),
    ("m", 60_000_000_000),
    ("h", 3_600_000_000_000),
];

/// Nanoseconds in one millisecond.
const NANOS_PER_MILLI: u128 = 1_000_000;

/// The longest duration Go accepts: `i64::MAX` nanoseconds (about 292 years).
const MAX_NANOS: u128 = i64::MAX as u128;

/// Fraction digits that are read; later digits are below one nanosecond and ignored.
const MAX_FRACTION_DIGITS: usize = 18;

/// Parses a Go duration into milliseconds (sub-millisecond parts are cut).
///
/// Returns `None` when the text is not a Go duration or is longer than Go allows.
pub(super) fn parse_go_duration_ms(text: &str) -> Option<i64> {
    let (negative, unsigned) = split_sign(text);
    if unsigned == "0" {
        return Some(0);
    }
    if unsigned.is_empty() {
        return None;
    }
    let mut total_nanos: u128 = 0;
    let mut rest = unsigned;
    while !rest.is_empty() {
        let (component_nanos, after) = parse_component(rest)?;
        total_nanos = total_nanos.checked_add(component_nanos)?;
        rest = after;
    }
    if total_nanos > MAX_NANOS {
        return None;
    }
    let millis = i64::try_from(total_nanos / NANOS_PER_MILLI).ok()?;
    Some(if negative { -millis } else { millis })
}

/// Splits a leading `-` or `+` sign. Returns whether the duration is negative.
fn split_sign(text: &str) -> (bool, &str) {
    if let Some(rest) = text.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = text.strip_prefix('+') {
        (false, rest)
    } else {
        (false, text)
    }
}

/// Parses one `<number><unit>` component (`1h`, `1.5m`, `.5s`) at the start of `text`.
/// Returns its length in nanoseconds and the rest of the text.
fn parse_component(text: &str) -> Option<(u128, &str)> {
    let (whole_digits, rest) = split_digits(text);
    let (fraction_digits, rest) = match rest.strip_prefix('.') {
        Some(after_dot) => split_digits(after_dot),
        None => ("", rest),
    };
    if whole_digits.is_empty() && fraction_digits.is_empty() {
        return None;
    }
    let (unit, rest) = split_unit(rest);
    let unit_nanos = unit_nanos(unit)?;
    let whole_nanos = parse_digits(whole_digits)?.checked_mul(unit_nanos)?;
    let fraction_nanos = fraction_nanos(fraction_digits, unit_nanos)?;
    Some((whole_nanos.checked_add(fraction_nanos)?, rest))
}

/// Splits the leading ASCII digits of `text`.
fn split_digits(text: &str) -> (&str, &str) {
    let end = text
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(text.len());
    text.split_at(end)
}

/// Splits the unit at the start of `text`: everything up to the next digit or dot.
fn split_unit(text: &str) -> (&str, &str) {
    let end = text
        .find(|character: char| character.is_ascii_digit() || character == '.')
        .unwrap_or(text.len());
    text.split_at(end)
}

/// Nanoseconds in one `unit`, or `None` for an unknown or missing unit.
fn unit_nanos(unit: &str) -> Option<u128> {
    UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|(_, nanos)| *nanos)
}

/// Parses ASCII digits; an empty text is 0 (`.5h` has no whole part).
fn parse_digits(digits: &str) -> Option<u128> {
    if digits.is_empty() {
        return Some(0);
    }
    digits.parse().ok()
}

/// The nanoseconds of the fraction `0.<digits>` of one unit.
fn fraction_nanos(digits: &str, unit_nanos: u128) -> Option<u128> {
    let kept_length = digits.len().min(MAX_FRACTION_DIGITS);
    let (kept, _ignored) = digits.split_at(kept_length);
    let numerator = parse_digits(kept)?;
    let denominator = 10_u128.checked_pow(u32::try_from(kept_length).ok()?)?;
    Some(numerator.checked_mul(unit_nanos)? / denominator)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: i64 = 1_000;
    const MINUTE: i64 = 60 * SECOND;
    const HOUR: i64 = 60 * MINUTE;

    #[test]
    fn parses_what_eso_writes() {
        assert_eq!(parse_go_duration_ms("0"), Some(0));
        assert_eq!(parse_go_duration_ms("0s"), Some(0));
        assert_eq!(parse_go_duration_ms("1h"), Some(HOUR));
        assert_eq!(parse_go_duration_ms("15m"), Some(15 * MINUTE));
        assert_eq!(parse_go_duration_ms("30s"), Some(30 * SECOND));
        assert_eq!(parse_go_duration_ms("1h30m"), Some(HOUR + 30 * MINUTE));
        // Go `Duration.String()`, which the API server sends back.
        assert_eq!(parse_go_duration_ms("1h0m0s"), Some(HOUR));
        assert_eq!(parse_go_duration_ms("2h45m30s"), Some(9_930 * SECOND));
    }

    #[test]
    fn parses_fractions_and_small_units() {
        assert_eq!(parse_go_duration_ms("1.5h"), Some(90 * MINUTE));
        assert_eq!(parse_go_duration_ms(".5m"), Some(30 * SECOND));
        assert_eq!(parse_go_duration_ms("1.m"), Some(MINUTE));
        assert_eq!(parse_go_duration_ms("250ms"), Some(250));
        assert_eq!(parse_go_duration_ms("1500us"), Some(1));
        assert_eq!(parse_go_duration_ms("1500\u{b5}s"), Some(1));
        assert_eq!(parse_go_duration_ms("1500\u{3bc}s"), Some(1));
        assert_eq!(parse_go_duration_ms("999999ns"), Some(0));
        assert_eq!(
            parse_go_duration_ms("1.0000000000000000000001s"),
            Some(SECOND)
        );
    }

    #[test]
    fn keeps_the_sign() {
        assert_eq!(parse_go_duration_ms("-1h"), Some(-HOUR));
        assert_eq!(parse_go_duration_ms("+1h"), Some(HOUR));
        assert_eq!(parse_go_duration_ms("-0"), Some(0));
    }

    #[test]
    fn rejects_what_go_rejects() {
        for text in [
            "", "-", "00", "1", "h", ".", ".h", "1d", "1 h", " 1h", "1h ", "1hh", "1.2.3s", "abc",
            "1H",
        ] {
            assert_eq!(parse_go_duration_ms(text), None, "{text:?}");
        }
    }

    #[test]
    fn rejects_durations_longer_than_go_allows() {
        // 2562047h is about i64::MAX nanoseconds; 2562048h is more.
        assert!(parse_go_duration_ms("2562047h").is_some());
        assert_eq!(parse_go_duration_ms("2562048h"), None);
        assert_eq!(
            parse_go_duration_ms("99999999999999999999999999999999999999999h"),
            None
        );
    }
}
