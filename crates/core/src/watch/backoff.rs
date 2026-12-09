//! Retry delays of the watcher: exponential backoff with jitter, a slow
//! retry for refusals, and the `Retry-After` floor of a 429.
//!
//! kube-runtime uses the `backon` crate; this is a small replacement with the same
//! shape (800 ms doubling up to 30 s, reset after progress).

use std::time::Duration;

/// First backoff delay (before jitter).
pub(crate) const BACKOFF_MIN: Duration = Duration::from_millis(800);

/// Longest backoff delay (before jitter).
pub(crate) const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// Delay before retrying after a refusal (403, a second 401, credentials that cannot
/// be obtained): these need an admin or the user, so retrying fast is useless.
pub(crate) const SLOW_RETRY: Duration = Duration::from_secs(60);

/// Longest `Retry-After` the watcher honours. A larger value (a buggy server or proxy
/// sending `86400`, or `u64::MAX` seconds) is clamped to this, so that one bad header
/// cannot put a watch to sleep for a day and the UI never shows an absurd delay.
pub(crate) const RETRY_AFTER_MAX: Duration = Duration::from_secs(300);

/// Most random time added on top of a `Retry-After`, so that the watches of a context
/// do not all come back in the same instant.
const RETRY_AFTER_JITTER: Duration = Duration::from_secs(1);

/// Most random delay before the first list of a background watch.
pub(crate) const START_JITTER: Duration = Duration::from_millis(250);

/// The exponential backoff of one watch.
#[derive(Debug, Default)]
pub(crate) struct Backoff {
    /// Failures since the last progress.
    attempt: u32,
}

impl Backoff {
    /// The next delay: [`BACKOFF_MIN`] doubled per failure, at most [`BACKOFF_MAX`],
    /// then jittered between half of it and all of it.
    pub(crate) fn next_delay(&mut self) -> Duration {
        let factor = 2u32.saturating_pow(self.attempt);
        let base = BACKOFF_MIN.saturating_mul(factor).min(BACKOFF_MAX);
        self.attempt = self.attempt.saturating_add(1);
        jittered(base)
    }

    /// The delay before a relist after `410 Gone`: none the first time (the usual
    /// case: the watch fell out of the server's window), backoff when it repeats
    /// without progress (a server that keeps answering 410).
    pub(crate) fn relist_delay(&mut self) -> Duration {
        if self.attempt == 0 {
            self.attempt = 1;
            Duration::ZERO
        } else {
            self.next_delay()
        }
    }

    /// The delay after a 429: at least `retry_after` plus a little jitter, at least the
    /// backoff, and never more than [`RETRY_AFTER_MAX`].
    pub(crate) fn throttled_delay(&mut self, retry_after: Option<Duration>) -> Duration {
        let backoff = self.next_delay();
        match retry_after {
            Some(retry_after) => {
                let jittered = retry_after.saturating_add(random_below(RETRY_AFTER_JITTER));
                backoff.max(clamp_retry_after(jittered))
            }
            None => backoff,
        }
    }

    /// The watch made progress (an event, a bookmark, a watch that ran its course).
    pub(crate) fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// A `Retry-After` delay, at most [`RETRY_AFTER_MAX`].
pub(crate) fn clamp_retry_after(retry_after: Duration) -> Duration {
    retry_after.min(RETRY_AFTER_MAX)
}

/// The slow retry delay, jittered.
pub(crate) fn slow_retry_delay() -> Duration {
    jittered(SLOW_RETRY)
}

/// A delay between `base / 2` and `base` ("equal jitter").
pub(crate) fn jittered(base: Duration) -> Duration {
    let half = base / 2;
    half + random_below(base - half)
}

/// A random delay in `[0, limit)`; zero when no random number is available.
pub(crate) fn random_below(limit: Duration) -> Duration {
    let Ok(limit_nanos) = u64::try_from(limit.as_nanos()) else {
        return limit;
    };
    if limit_nanos == 0 {
        return Duration::ZERO;
    }
    let random = getrandom::u64().unwrap_or(0);
    Duration::from_nanos(random % limit_nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_the_maximum_and_resets() {
        let mut backoff = Backoff::default();
        let first = backoff.next_delay();
        assert!(
            first >= BACKOFF_MIN / 2 && first <= BACKOFF_MIN,
            "{first:?}"
        );
        let second = backoff.next_delay();
        assert!(
            second >= BACKOFF_MIN && second <= BACKOFF_MIN * 2,
            "{second:?}"
        );
        for _ in 0..40 {
            assert!(backoff.next_delay() <= BACKOFF_MAX);
        }
        backoff.reset();
        assert!(backoff.next_delay() <= BACKOFF_MIN);
    }

    #[test]
    fn the_first_relist_is_immediate_then_backs_off() {
        let mut backoff = Backoff::default();
        assert_eq!(backoff.relist_delay(), Duration::ZERO);
        assert!(backoff.relist_delay() >= BACKOFF_MIN);
    }

    #[test]
    fn throttling_waits_at_least_retry_after() {
        let mut backoff = Backoff::default();
        let delay = backoff.throttled_delay(Some(Duration::from_secs(7)));
        assert!(delay >= Duration::from_secs(7) && delay < Duration::from_secs(8));
        assert!(backoff.throttled_delay(None) <= BACKOFF_MIN * 2);
    }

    #[test]
    fn an_absurd_retry_after_is_clamped() {
        let mut backoff = Backoff::default();
        let delay = backoff.throttled_delay(Some(Duration::from_secs(u64::MAX)));
        assert_eq!(delay, RETRY_AFTER_MAX);
        assert_eq!(
            clamp_retry_after(Duration::from_secs(86_400)),
            RETRY_AFTER_MAX
        );
        assert_eq!(
            clamp_retry_after(Duration::from_secs(7)),
            Duration::from_secs(7)
        );
    }

    #[test]
    fn jitter_stays_in_range() {
        for _ in 0..100 {
            let delay = jittered(Duration::from_secs(10));
            assert!(delay >= Duration::from_secs(5) && delay <= Duration::from_secs(10));
        }
        assert_eq!(random_below(Duration::ZERO), Duration::ZERO);
    }
}
