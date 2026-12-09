//! Times of the generated objects.

use kd_api::UnixMillis;
use kd_core::model::time::format_rfc3339;

/// One second, one minute, one hour and one day in milliseconds.
pub(crate) const SECOND: i64 = 1_000;
/// One minute in milliseconds.
pub(crate) const MINUTE: i64 = 60 * SECOND;
/// One hour in milliseconds.
pub(crate) const HOUR: i64 = 60 * MINUTE;
/// One day in milliseconds.
pub(crate) const DAY: i64 = 24 * HOUR;

/// An RFC 3339 time in whole seconds, as the API server writes it
/// (`2026-11-14T08:00:00Z`). An out of range time gives the Unix epoch.
pub(crate) fn rfc3339(at: UnixMillis) -> String {
    format_rfc3339(whole_second(at)).unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

/// `at` rounded down to the second.
pub(crate) fn whole_second(at: UnixMillis) -> UnixMillis {
    at - at.rem_euclid(SECOND)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_in_whole_seconds() {
        assert_eq!(rfc3339(1_794_643_200_999), "2026-11-14T08:00:00Z");
    }
}
