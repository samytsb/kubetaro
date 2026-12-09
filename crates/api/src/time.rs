//! Time representation used across the API.

/// A point in time, as milliseconds since the Unix epoch (UTC).
///
/// Every timestamp of the API uses this type, so that the JSON form is a plain integer
/// and no time crate leaks into the UI crates. The core converts RFC 3339 strings from the
/// cluster into this form at decoding time.
pub type UnixMillis = i64;

/// A duration in milliseconds (for example a `refreshInterval`).
pub type DurationMillis = i64;
