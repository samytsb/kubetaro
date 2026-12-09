//! Panic hook and restart policy.
//!
//! The hook writes `panic-<UTC time>.txt` (version, thread, location, message,
//! `std::backtrace`) in the logs folder, then lets the previous hook run. The message of
//! a panic is code text, not data; it still goes through [`crate::logging::redact`].
//! The path of the last report is kept for the UI ([`last_panic_report`]) and the
//! diagnostic report ([`panic_reports`]).
//!
//! Restarts are process relaunches by the shell ([`crate::cli::CliArgs::relaunch_args`]):
//! the first restart starts from the snapshot, the second and third from an empty cache
//! with the partition quarantined, and a fourth panic in 10 minutes leaves the app
//! offline (`generic.engine_offline`). The decision depends on the **relaunch chain**,
//! not on the report files: each relaunch passes `--restart-count` and one
//! `--restart-at <unix-ms>` per recent restart, so the policy holds even when no report
//! can be written (full disk, read-only logs folder). The relaunched process learns the
//! decision that started it with [`crate::cli::CliArgs::restart_decision`].

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use kd_api::time::DurationMillis;
use kd_api::{Code, UnixMillis};

/// Most restarts in [`RESTART_WINDOW_MS`].
pub const MAX_RESTARTS: usize = 3;

/// The restart window (10 minutes).
pub const RESTART_WINDOW_MS: DurationMillis = 10 * 60 * 1_000;

/// Prefix of a report name.
const PREFIX: &str = "panic-";
/// Extension of a report name.
const EXTENSION: &str = ".txt";
/// UTC time format of a report name.
const TIME_FORMAT: &str = "%Y%m%dT%H%M%S";

/// The report written by the last panic of this process.
static LAST_REPORT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Installs the hook that writes `panic-<time>.txt` into `logs_dir`.
///
/// The hook never panics itself: a report that cannot be written is only reported
/// by the previous hook (stderr). It logs the path of the report at `error`, unless
/// the panic happened inside the log writer.
pub fn install_panic_hook(logs_dir: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = now_millis();
        let text = report_text(info, at);
        match write_panic_report(&logs_dir, at, &text) {
            Ok(path) => {
                if !crate::logging::is_writing_on_this_thread() {
                    tracing::error!(report = %path.display(), "panic, report written");
                }
                *LAST_REPORT.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
            }
            Err(_) => {
                if !crate::logging::is_writing_on_this_thread() {
                    tracing::error!(dir = %logs_dir.display(), "panic, report not written");
                }
            }
        }
        previous(info);
    }));
}

/// The report written by the last panic of this process, if any.
pub fn last_panic_report() -> Option<PathBuf> {
    LAST_REPORT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Writes `text` as the report of a panic at `at` in `logs_dir` (created if needed),
/// and returns its path. Two panics in the same second get `-2`, `-3`... suffixes.
pub fn write_panic_report(logs_dir: &Path, at: UnixMillis, text: &str) -> io::Result<PathBuf> {
    crate::settings::create_private_dir(logs_dir)?;
    let name = panic_file_name(at);
    let stem = name.trim_end_matches(EXTENSION);
    for attempt in 1..=100u32 {
        let path = if attempt == 1 {
            logs_dir.join(&name)
        } else {
            logs_dir.join(format!("{stem}-{attempt}{EXTENSION}"))
        };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                file.sync_all()?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many panic reports in one second",
    ))
}

/// The name of the report written at `at` (`panic-20261115T083000Z.txt`). A time out
/// of range gives the name of the Unix epoch.
pub fn panic_file_name(at: UnixMillis) -> String {
    let time = Timestamp::from_millisecond(at).unwrap_or(Timestamp::UNIX_EPOCH);
    format!("{PREFIX}{}Z{EXTENSION}", time.strftime(TIME_FORMAT))
}

/// The time of the report at `path` (second precision), from its name; `None` for a
/// file that is not a report.
pub fn panic_report_time(path: &Path) -> Option<UnixMillis> {
    parse_report_name(path.file_name()?.to_str()?).map(|(at, _)| at)
}

/// Whether `name` is the name of a panic report (for log retention).
pub(crate) fn is_report_name(name: &str) -> bool {
    parse_report_name(name).is_some()
}

/// The time and the same-second number (1 for no suffix) of a report name.
fn parse_report_name(name: &str) -> Option<(UnixMillis, u32)> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(EXTENSION)?;
    let (time, number) = match rest.split_once("Z-") {
        Some((time, number)) => (time, number.parse::<u32>().ok()?),
        None => (rest.strip_suffix('Z')?, 1),
    };
    // `strptime` accepts some variable widths: only the exact form is a report.
    if time.len() != 15 {
        return None;
    }
    let civil = DateTime::strptime(TIME_FORMAT, time).ok()?;
    let at = civil
        .to_zoned(TimeZone::UTC)
        .ok()?
        .timestamp()
        .as_millisecond();
    Some((at, number))
}

/// How the next start after a panic runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartDecision {
    /// Restart, reading the snapshot.
    FromSnapshot,
    /// Restart from an empty cache, the partition moved to quarantine.
    FromEmptyCache,
    /// Too many restarts: stay offline with `generic.engine_offline`.
    StayOffline,
}

impl RestartDecision {
    /// The notice the UI shows after this decision: `generic.engine_restarted` (with
    /// the report path) or `generic.engine_offline` (with the restart count).
    pub fn code(self) -> Code {
        match self {
            RestartDecision::FromSnapshot | RestartDecision::FromEmptyCache => {
                Code::GenericEngineRestarted
            }
            RestartDecision::StayOffline => Code::GenericEngineOffline,
        }
    }
}

/// The decision for a panic at `now`, given the relaunch chain of this process.
///
/// - `restart_count` is the number of restarts that led to this process
///   ([`crate::cli::CliArgs::restart_count`], 0 on a normal start).
/// - `earlier_restarts` are the times of those restarts
///   ([`crate::cli::CliArgs::restart_times`]). The panic happening at `now` is **not**
///   one of them.
///
/// A restart whose time is known counts only when it is in the last
/// [`RESTART_WINDOW_MS`] (a time in the future, from a clock moved back, counts too, so a
/// clock change never allows more restarts). A restart whose time is unknown (when
/// `restart_count` is larger than the number of times) always counts. Report files are
/// not used, so a report that could not be written changes nothing.
///
/// No earlier restart gives [`RestartDecision::FromSnapshot`], one or two give
/// [`RestartDecision::FromEmptyCache`], [`MAX_RESTARTS`] or more give
/// [`RestartDecision::StayOffline`]: at most 3 restarts in 10 minutes.
pub fn next_restart(
    restart_count: u32,
    earlier_restarts: &[UnixMillis],
    now: UnixMillis,
) -> RestartDecision {
    let known = earlier_restarts.len();
    let unknown = usize::try_from(restart_count)
        .unwrap_or(usize::MAX)
        .saturating_sub(known);
    let recent = earlier_restarts
        .iter()
        .filter(|at| is_recent(**at, now))
        .count();
    match recent.saturating_add(unknown) {
        0 => RestartDecision::FromSnapshot,
        count if count < MAX_RESTARTS => RestartDecision::FromEmptyCache,
        _ => RestartDecision::StayOffline,
    }
}

/// Whether a restart at `at` is in the restart window that ends at `now` (times in the
/// future count).
pub(crate) fn is_recent(at: UnixMillis, now: UnixMillis) -> bool {
    now.saturating_sub(at) < RESTART_WINDOW_MS
}

/// The panic reports of `logs_dir`, newest first (for the diagnostic report). An
/// unreadable folder gives none.
pub fn panic_reports(logs_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(logs_dir) else {
        return Vec::new();
    };
    let mut reports: Vec<((UnixMillis, u32), PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let key = parse_report_name(entry.file_name().to_str()?)?;
            Some((key, entry.path()))
        })
        .collect();
    reports.sort_by_key(|(key, _)| std::cmp::Reverse(*key));
    reports.into_iter().map(|(_, path)| path).collect()
}

/// The text of the report of `info`.
fn report_text(info: &PanicHookInfo<'_>, at: UnixMillis) -> String {
    let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = info.payload().downcast_ref::<String>() {
        text.clone()
    } else {
        "(no message)".to_string()
    };
    let location = info
        .location()
        .map(|location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        })
        .unwrap_or_else(|| "unknown".to_string());
    let thread = std::thread::current();
    let time = Timestamp::from_millisecond(at).unwrap_or(Timestamp::UNIX_EPOCH);
    let backtrace = std::backtrace::Backtrace::force_capture();
    let text = format!(
        "Kubetaro {version} panic report\n\
         time: {time}\n\
         thread: {thread}\n\
         location: {location}\n\
         message: {message}\n\
         \n\
         backtrace:\n{backtrace}\n",
        version = env!("CARGO_PKG_VERSION"),
        thread = thread.name().unwrap_or("unnamed"),
    );
    crate::logging::redact(&text).into_owned()
}

/// The wall-clock time.
fn now_millis() -> UnixMillis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| UnixMillis::try_from(elapsed.as_millis()).unwrap_or(UnixMillis::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-15T08:30:00Z.
    const AT: UnixMillis = 1_794_731_400_000;

    #[test]
    fn report_names_use_utc_seconds() {
        assert_eq!(panic_file_name(AT), "panic-20261115T083000Z.txt");
        assert_eq!(panic_file_name(AT + 999), "panic-20261115T083000Z.txt");
        assert_eq!(panic_file_name(i64::MAX), "panic-19700101T000000Z.txt");
    }

    #[test]
    fn report_names_parse_back() {
        assert_eq!(
            panic_report_time(Path::new("/logs/panic-20261115T083000Z.txt")),
            Some(AT)
        );
        assert_eq!(
            parse_report_name("panic-20261115T083000Z-3.txt"),
            Some((AT, 3))
        );
        for name in [
            "panic-.txt",
            "panic-20261115T083000.txt",
            "panic-2026111T083000Z.txt",
            "panic-20261115T083000Z-x.txt",
            "kubetaro.log",
        ] {
            assert_eq!(parse_report_name(name), None, "{name}");
        }
    }

    #[test]
    fn restarts_go_snapshot_then_empty_cache_then_offline() {
        let minute = 60 * 1_000;
        assert_eq!(next_restart(0, &[], AT), RestartDecision::FromSnapshot);
        assert_eq!(
            next_restart(1, &[AT - minute], AT),
            RestartDecision::FromEmptyCache
        );
        assert_eq!(
            next_restart(2, &[AT - 2 * minute, AT - minute], AT),
            RestartDecision::FromEmptyCache
        );
        assert_eq!(
            next_restart(3, &[AT - 3 * minute, AT - 2 * minute, AT - minute], AT),
            RestartDecision::StayOffline
        );
        assert_eq!(
            RestartDecision::StayOffline.code(),
            Code::GenericEngineOffline
        );
        assert_eq!(
            RestartDecision::FromSnapshot.code(),
            Code::GenericEngineRestarted
        );
    }

    #[test]
    fn restarts_older_than_the_window_do_not_count() {
        let old = AT - RESTART_WINDOW_MS;
        assert_eq!(
            next_restart(3, &[old - 2, old - 1, old], AT),
            RestartDecision::FromSnapshot
        );
        // A restart "in the future" (clock moved back) still counts.
        assert_eq!(
            next_restart(1, &[AT + 5_000], AT),
            RestartDecision::FromEmptyCache
        );
    }

    #[test]
    fn restarts_without_a_time_always_count() {
        // `--restart-count` without `--restart-at`: no time, so no window.
        assert_eq!(next_restart(1, &[], AT), RestartDecision::FromEmptyCache);
        assert_eq!(next_restart(3, &[], AT), RestartDecision::StayOffline);
        assert_eq!(
            next_restart(u32::MAX, &[], AT),
            RestartDecision::StayOffline
        );
        // Two known old restarts and one unknown: only the unknown one counts.
        let old = AT - 2 * RESTART_WINDOW_MS;
        assert_eq!(
            next_restart(3, &[old, old + 1], AT),
            RestartDecision::FromEmptyCache
        );
    }
}
