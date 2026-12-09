//! The host clock: the system wall-clock time in Unix milliseconds.

use std::time::{SystemTime, UNIX_EPOCH};

use kd_api::UnixMillis;

/// The system wall-clock time, in Unix milliseconds (0 if the clock is before 1970).
pub(crate) fn system_now() -> UnixMillis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
