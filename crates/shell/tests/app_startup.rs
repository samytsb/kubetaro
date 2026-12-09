//! `kd_shell::app_startup`: the lock and the restart decision of a relaunched process, the
//! quarantine of the store partitions on the second restart, the offline stop after three
//! restarts in 10 minutes, and the relaunch arguments.

use std::ffi::OsString;
use std::path::Path;

use kd_api::Code;
use kd_shell::app_startup::{
    PARTITIONS_DIR, QUARANTINE_DIR, Relaunch, guard_at, quarantine_partitions, relaunch_with,
};
use kd_shell::cli::{CliArgs, Startup, parse};
use kd_shell::lock::LockError;
use kd_shell::panic::RestartDecision;
use kd_shell::settings::AppDirs;

/// 2026-11-15T08:30:00Z.
const NOW: i64 = 1_794_731_400_000;
const MINUTE: i64 = 60_000;

/// App folders inside `root`.
fn dirs(root: &Path) -> AppDirs {
    AppDirs {
        config: root.join("config"),
        data: root.join("data"),
        cache: root.join("cache"),
        logs: root.join("logs"),
    }
}

/// The arguments of a process relaunched after `count` restarts at `times`.
fn relaunched(count: u32, times: &[i64]) -> CliArgs {
    CliArgs {
        restart_count: count,
        restart_times: times.to_vec(),
        ..CliArgs::default()
    }
}

/// A store file of a fake partition.
fn write_partition(dirs: &AppDirs) {
    let partition = dirs.cache.join(PARTITIONS_DIR).join("ab".repeat(32));
    std::fs::create_dir_all(&partition).expect("partition folder");
    std::fs::write(partition.join("unconfirmed.sqlite"), b"store").expect("store file");
}

#[test]
fn a_normal_start_takes_the_lock_and_shows_no_notice() {
    let root = tempfile::tempdir().expect("temp folder");
    let dirs = dirs(root.path());
    write_partition(&dirs);
    let startup = guard_at(&CliArgs::default(), &dirs, NOW).expect("lock taken");
    assert_eq!(startup.restart_decision(), None);
    assert!(startup.notice().is_none());
    assert!(startup.may_start_engine());
    assert!(startup.quarantined().is_none());
    assert_eq!(startup.lock().path(), dirs.lock_file());
    // A second instance is refused while the first one runs.
    let second = guard_at(&CliArgs::default(), &dirs, NOW).expect_err("second instance");
    assert_eq!(second.code(), Code::StoreLocked);
    assert!(matches!(second, LockError::AlreadyHeld { .. }));
    drop(startup);
    assert!(dirs.cache.join(PARTITIONS_DIR).is_dir(), "nothing moved");
}

#[test]
fn the_first_restart_keeps_the_snapshot() {
    let root = tempfile::tempdir().expect("temp folder");
    let dirs = dirs(root.path());
    write_partition(&dirs);
    let report = kd_shell::panic::write_panic_report(&dirs.logs, NOW - MINUTE, "report")
        .expect("report written");
    let startup = guard_at(&relaunched(1, &[NOW - MINUTE]), &dirs, NOW).expect("lock taken");
    assert_eq!(
        startup.restart_decision(),
        Some(RestartDecision::FromSnapshot)
    );
    assert!(startup.quarantined().is_none());
    assert!(
        dirs.cache.join(PARTITIONS_DIR).is_dir(),
        "the snapshot stays"
    );
    let (code, params) = startup.notice().expect("a notice");
    assert_eq!(*code, Code::GenericEngineRestarted);
    assert_eq!(
        params.get("path").map(String::as_str),
        Some(report.display().to_string().as_str())
    );
    assert!(startup.may_start_engine());
}

#[test]
fn the_second_restart_quarantines_the_partitions() {
    let root = tempfile::tempdir().expect("temp folder");
    let dirs = dirs(root.path());
    write_partition(&dirs);
    let args = relaunched(2, &[NOW - 2 * MINUTE, NOW - MINUTE]);
    let startup = guard_at(&args, &dirs, NOW).expect("lock taken");
    assert_eq!(
        startup.restart_decision(),
        Some(RestartDecision::FromEmptyCache)
    );
    let moved = startup.quarantined().expect("quarantined").to_path_buf();
    assert_eq!(
        moved,
        dirs.cache
            .join(QUARANTINE_DIR)
            .join(format!("{PARTITIONS_DIR}-{NOW}"))
    );
    assert!(!dirs.cache.join(PARTITIONS_DIR).exists(), "empty cache");
    assert!(
        moved
            .join("ab".repeat(32))
            .join("unconfirmed.sqlite")
            .is_file()
    );
    let (code, _) = startup.notice().expect("a notice");
    assert_eq!(*code, Code::GenericEngineRestarted);
    assert!(startup.may_start_engine());
    drop(startup);

    // The same name is taken: the next quarantine gets a suffix; nothing to move is fine.
    write_partition(&dirs);
    let second = quarantine_partitions(&dirs, NOW).expect("moved");
    assert_eq!(
        second.as_deref(),
        Some(
            dirs.cache
                .join(QUARANTINE_DIR)
                .join(format!("{PARTITIONS_DIR}-{NOW}-2"))
                .as_path()
        )
    );
    assert_eq!(quarantine_partitions(&dirs, NOW).expect("nothing"), None);
}

#[test]
fn a_fourth_panic_in_ten_minutes_stays_offline_and_never_relaunches() {
    let root = tempfile::tempdir().expect("temp folder");
    let dirs = dirs(root.path());
    let times = [
        NOW - 4 * MINUTE,
        NOW - 3 * MINUTE,
        NOW - 2 * MINUTE,
        NOW - MINUTE,
    ];
    let args = relaunched(4, &times);
    let startup = guard_at(&args, &dirs, NOW).expect("lock taken");
    assert_eq!(
        startup.restart_decision(),
        Some(RestartDecision::StayOffline)
    );
    assert!(!startup.may_start_engine());
    let (code, params) = startup.notice().expect("a notice");
    assert_eq!(*code, Code::GenericEngineOffline);
    assert_eq!(params.get("count").map(String::as_str), Some("4"));
    let mut spawned = false;
    let outcome = relaunch_with(startup, &args, NOW, |_| {
        spawned = true;
        Ok(())
    })
    .expect("no error");
    assert_eq!(outcome, Relaunch::NotRelaunched);
    assert!(!spawned);
}

#[test]
fn a_core_panic_relaunches_with_the_restart_chain_after_releasing_the_lock() {
    let root = tempfile::tempdir().expect("temp folder");
    let dirs = dirs(root.path());
    let args = CliArgs {
        context: Some("kind-s1".to_string()),
        ui_args: vec![OsString::from("--window=1280x800")],
        ..CliArgs::default()
    };
    let mut steps = Vec::new();
    for (round, expected) in [
        RestartDecision::FromSnapshot,
        RestartDecision::FromEmptyCache,
        RestartDecision::FromEmptyCache,
        RestartDecision::StayOffline,
    ]
    .into_iter()
    .enumerate()
    {
        // Each process of the chain: its own arguments, the lock, a panic a minute in.
        let current = steps.last().cloned().unwrap_or_else(|| args.clone());
        let now = NOW + i64::try_from(round).unwrap_or(0) * MINUTE;
        let startup = guard_at(&current, &dirs, now).expect("lock taken");
        let mut next = None;
        let outcome = relaunch_with(startup, &current, now, |next_args| {
            // The lock is already free for the new process.
            let lock = kd_shell::lock::InstanceLock::acquire(&dirs.lock_file());
            assert!(lock.is_ok(), "the lock is still held");
            next = Some(next_args.to_vec());
            Ok(())
        })
        .expect("relaunched");
        assert_eq!(outcome, Relaunch::Started { decision: expected });
        let next_args = next.expect("spawned");
        let Ok(Startup::Run(parsed)) = parse(next_args) else {
            panic!("the relaunch arguments parse");
        };
        assert_eq!(parsed.context.as_deref(), Some("kind-s1"));
        assert_eq!(parsed.ui_args, vec![OsString::from("--window=1280x800")]);
        assert_eq!(parsed.restart_decision(), Some(expected));
        steps.push(parsed);
    }
    // The offline process does not relaunch again.
    let last = steps.last().cloned().expect("a chain");
    let startup = guard_at(&last, &dirs, NOW + 5 * MINUTE).expect("lock taken");
    assert!(!startup.may_start_engine());
    let outcome = relaunch_with(startup, &last, NOW + 5 * MINUTE, |_| Ok(())).expect("no error");
    assert_eq!(outcome, Relaunch::NotRelaunched);
}

#[test]
fn a_failed_spawn_is_reported() {
    let root = tempfile::tempdir().expect("temp folder");
    let dirs = dirs(root.path());
    let startup = guard_at(&CliArgs::default(), &dirs, NOW).expect("lock taken");
    let error = relaunch_with(startup, &CliArgs::default(), NOW, |_| {
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    })
    .expect_err("spawn failed");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    // The lock was released anyway.
    assert!(kd_shell::lock::InstanceLock::acquire(&dirs.lock_file()).is_ok());
}
