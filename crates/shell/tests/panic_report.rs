//! The panic hook writes `panic-<time>.txt` in the logs folder and keeps its path; the
//! reports list newest first.
//!
//! One test installs the process-wide hook: the others only call the pure functions.
//! Restarts follow the relaunch chain, not the report files.

use std::path::{Path, PathBuf};

use kd_shell::cli::{self, CliArgs, Startup};
use kd_shell::panic::{
    RestartDecision, install_panic_hook, last_panic_report, panic_file_name, panic_report_time,
    panic_reports, write_panic_report,
};

/// A fresh folder for `name` under the cargo test temp folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("kd-shell-panic")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A JWT-shaped witness: the report must not keep it.
const JWT_WITNESS: &str = "eyJhbGciOiJSUzI1NiJ9.eyJ3aXRuZXNzIjoicGFuaWMifQ.c2lnbmF0dXJl";

#[test]
fn a_panic_writes_a_report_with_location_and_backtrace() {
    let logs = scratch("hook").join("logs");
    install_panic_hook(logs.clone());
    let result = std::thread::Builder::new()
        .name("engine".to_string())
        .spawn(|| panic!("injected engine panic, token {JWT_WITNESS}"))
        .expect("spawn")
        .join();
    assert!(result.is_err());

    let report = last_panic_report().expect("a report path");
    assert!(report.starts_with(&logs), "{}", report.display());
    assert!(panic_report_time(&report).is_some());
    assert_eq!(panic_reports(&logs), vec![report.clone()]);

    let text = std::fs::read_to_string(&report).expect("report");
    assert!(text.contains("thread: engine"), "{text}");
    assert!(text.contains("message: injected engine panic"), "{text}");
    assert!(text.contains("panic_report.rs:"), "{text}");
    assert!(text.contains("backtrace:"), "{text}");
    assert!(!text.contains(JWT_WITNESS), "{text}");
    assert!(!text.contains("eyJ3aXRuZXNzIjoicGFuaWMifQ"), "{text}");
}

#[test]
fn reports_of_the_same_second_get_a_number_and_list_newest_first() {
    let logs = scratch("list");
    // 2026-11-15T08:30:00Z and one minute later.
    let at = 1_794_731_400_000;
    let first = write_panic_report(&logs, at, "first").expect("first");
    let second = write_panic_report(&logs, at + 500, "second").expect("second");
    let later = write_panic_report(&logs, at + 60_000, "later").expect("later");
    std::fs::write(logs.join("kubetaro.log"), "log").expect("log file");
    std::fs::write(logs.join("panic-notes.txt"), "not a report").expect("other file");

    assert_eq!(first, logs.join(panic_file_name(at)));
    assert_eq!(second, logs.join("panic-20261115T083000Z-2.txt"));
    assert_eq!(panic_reports(&logs), vec![later, second, first]);
    assert_eq!(panic_reports(&logs.join("absent")), Vec::<PathBuf>::new());
}

/// The relaunch chain alone enforces "at most 3 restarts in 10 minutes": with a logs
/// folder that cannot be written, no report exists, and the fourth panic still leaves
/// the app offline.
#[cfg(unix)]
#[test]
fn restarts_stop_after_three_even_when_no_report_can_be_written() {
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;

    let logs = scratch("read-only");
    std::fs::create_dir_all(&logs).expect("folder");
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let root = write_panic_report(&logs, 0, "probe").is_ok();

    let relaunch = |args: &CliArgs, at| -> CliArgs {
        match cli::parse(args.relaunch_args(at)) {
            Ok(Startup::Run(parsed)) => parsed,
            other => panic!("relaunch arguments: {other:?}"),
        }
    };
    let Ok(Startup::Run(mut args)) = cli::parse(Vec::<OsString>::new()) else {
        panic!("empty command line");
    };
    // 2026-11-15T08:30:00Z, then one panic a minute.
    let start = 1_794_731_400_000;
    let mut decisions = Vec::new();
    for step in 0..4 {
        let now = start + step * 60_000;
        if !root {
            assert!(write_panic_report(&logs, now, "report").is_err());
        }
        let decision = args.next_restart(now);
        decisions.push(decision);
        args = relaunch(&args, now);
        assert_eq!(args.restart_decision(), Some(decision));
    }
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    if !root {
        assert_eq!(panic_reports(&logs), Vec::<PathBuf>::new());
    }
    assert_eq!(
        decisions,
        [
            RestartDecision::FromSnapshot,
            RestartDecision::FromEmptyCache,
            RestartDecision::FromEmptyCache,
            RestartDecision::StayOffline,
        ]
    );
}
