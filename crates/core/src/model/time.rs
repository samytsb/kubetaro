//! Time helpers. The core uses `jiff` for RFC 3339 parsing; every timestamp of the model
//! is a [`UnixMillis`].

use kd_api::UnixMillis;
use thiserror::Error;

/// The text is not an RFC 3339 timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid RFC 3339 timestamp")]
pub struct InvalidTimestamp;

/// Parses an RFC 3339 timestamp such as `2026-11-14T08:42:28Z` into Unix milliseconds.
pub fn parse_rfc3339_millis(text: &str) -> Result<UnixMillis, InvalidTimestamp> {
    let timestamp: jiff::Timestamp = text.parse().map_err(|_| InvalidTimestamp)?;
    Ok(timestamp.as_millisecond())
}

/// Formats Unix milliseconds as an RFC 3339 timestamp in UTC (tests and the testkit).
#[cfg(any(test, feature = "testkit"))]
pub fn format_rfc3339(millis: UnixMillis) -> Result<String, InvalidTimestamp> {
    let timestamp = jiff::Timestamp::from_millisecond(millis).map_err(|_| InvalidTimestamp)?;
    Ok(timestamp.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utc_and_offsets() {
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:01Z"), Ok(1_000));
        assert_eq!(parse_rfc3339_millis("1970-01-01T01:00:01+01:00"), Ok(1_000));
        assert_eq!(parse_rfc3339_millis("yesterday"), Err(InvalidTimestamp));
    }

    #[test]
    fn format_round_trips() {
        let text = format_rfc3339(1_731_571_200_000).unwrap();
        assert_eq!(parse_rfc3339_millis(&text), Ok(1_731_571_200_000));
    }
}
