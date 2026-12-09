//! Raising the open files limit at startup.
//!
//! Each watch holds a connection (HTTP/1.1 servers) and the store holds a few files:
//! macOS starts GUI apps with a soft limit of 256. The soft limit is raised toward the
//! hard limit. On macOS the kernel also refuses values above `kern.maxfilesperproc`,
//! even when the hard limit is "unlimited": the highest accepted value is searched
//! instead of read with `sysctl`, so no unsafe code or extra process is needed.

/// The highest soft limit asked for, even when the hard limit is higher or unlimited.
pub const OPEN_FILES_CEILING: u64 = 1 << 20;

/// What [`raise_open_files_limit`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenFilesLimit {
    /// The soft limit was raised.
    Raised {
        /// The soft limit before.
        from: u64,
        /// The soft limit now.
        to: u64,
    },
    /// The soft limit was already as high as allowed (`u64::MAX` when unlimited).
    Unchanged {
        /// The soft limit.
        current: u64,
    },
    /// This build cannot change the limit (not a Unix system, or built without the
    /// system call crate; see the module documentation).
    Unsupported,
}

/// Raises the soft `RLIMIT_NOFILE` of the process toward the hard limit (at most
/// [`OPEN_FILES_CEILING`]). Called once at startup, before the first connection.
///
/// Uses `rustix` on Unix; on other platforms the function does nothing and returns
/// [`OpenFilesLimit::Unsupported`].
pub fn raise_open_files_limit() -> OpenFilesLimit {
    let outcome = platform::raise();
    if let OpenFilesLimit::Raised { from, to } = outcome {
        tracing::info!(from, to, "raised the open files limit");
    }
    outcome
}

/// The highest limit in `current..=ceiling` that `try_set` accepts, assuming that
/// `current` is accepted and that accepted values form a range from `current` up.
///
/// `try_set` applies the limit and says whether it was accepted; a refused value
/// changes nothing. When it returns, the last accepted value (the result) is the one in
/// force.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn highest_accepted_limit(
    current: u64,
    ceiling: u64,
    mut try_set: impl FnMut(u64) -> bool,
) -> u64 {
    if ceiling <= current {
        return current;
    }
    if try_set(ceiling) {
        return ceiling;
    }
    // `low` is accepted, `high` is refused.
    let (mut low, mut high) = (current, ceiling);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if try_set(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

#[cfg(unix)]
mod platform {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

    use super::{OPEN_FILES_CEILING, OpenFilesLimit, highest_accepted_limit};

    pub(super) fn raise() -> OpenFilesLimit {
        let limits = getrlimit(Resource::Nofile);
        let Some(current) = limits.current else {
            return OpenFilesLimit::Unchanged { current: u64::MAX };
        };
        let ceiling = limits.maximum.unwrap_or(u64::MAX).min(OPEN_FILES_CEILING);
        let best = highest_accepted_limit(current, ceiling, |value| {
            setrlimit(
                Resource::Nofile,
                Rlimit {
                    current: Some(value),
                    maximum: limits.maximum,
                },
            )
            .is_ok()
        });
        if best > current {
            OpenFilesLimit::Raised {
                from: current,
                to: best,
            }
        } else {
            OpenFilesLimit::Unchanged { current }
        }
    }
}

#[cfg(not(unix))]
mod platform {
    use super::OpenFilesLimit;

    pub(super) fn raise() -> OpenFilesLimit {
        OpenFilesLimit::Unsupported
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hard_limit_is_taken_when_accepted() {
        let mut tries = Vec::new();
        let best = highest_accepted_limit(256, 65_536, |value| {
            tries.push(value);
            true
        });
        assert_eq!(best, 65_536);
        assert_eq!(tries, [65_536]);
    }

    #[test]
    fn a_per_process_maximum_is_found_by_search() {
        // macOS: the hard limit is unlimited but the kernel refuses more than
        // kern.maxfilesperproc.
        let max_per_process = 245_760;
        let mut in_force = 256;
        let best = highest_accepted_limit(256, OPEN_FILES_CEILING, |value| {
            let accepted = value <= max_per_process;
            if accepted {
                in_force = value;
            }
            accepted
        });
        assert_eq!(best, max_per_process);
        assert_eq!(in_force, max_per_process);
    }

    #[test]
    fn nothing_changes_at_the_ceiling() {
        let best = highest_accepted_limit(4_096, 1_024, |_| panic!("no system call expected"));
        assert_eq!(best, 4_096);
    }

    #[test]
    fn the_process_limit_can_be_raised() {
        let outcome = raise_open_files_limit();
        if cfg!(unix) {
            assert_ne!(outcome, OpenFilesLimit::Unsupported);
        } else {
            assert_eq!(outcome, OpenFilesLimit::Unsupported);
        }
    }
}
