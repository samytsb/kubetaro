//! Log files: created 0600 in the logs folder, old files deleted at startup, levels and
//! the cap of the HTTP crates.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use kd_shell::logging::{self, LOG_FILE_NAME, LogConfig, LogLevel, prune_old_logs};

/// A fresh folder for `name` under the cargo test temp folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("kd-shell-log-files")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

/// Writes `name` in `dir`, last modified `age` ago.
fn file_aged(dir: &Path, name: &str, age: Duration) -> PathBuf {
    let path = dir.join(name);
    let file = std::fs::File::create(&path).expect("create");
    file.set_modified(SystemTime::now() - age)
        .expect("set mtime");
    path
}

#[test]
fn files_older_than_seven_days_are_deleted() {
    let dir = scratch("prune");
    let day = Duration::from_secs(24 * 60 * 60);
    let old_log = file_aged(&dir, "kubetaro.log.3", 8 * day);
    let old_report = file_aged(&dir, "panic-20261101T083000Z.txt", 8 * day);
    let recent_log = file_aged(&dir, "kubetaro.log.1", 6 * day);
    let foreign = file_aged(&dir, "notes.txt", 30 * day);

    assert_eq!(prune_old_logs(&dir, SystemTime::now()), 2);
    assert!(!old_log.exists() && !old_report.exists());
    assert!(recent_log.exists() && foreign.exists());
    assert_eq!(prune_old_logs(&dir.join("absent"), SystemTime::now()), 0);
}

#[test]
fn the_level_filters_and_the_cap_holds() {
    let dir = scratch("levels");
    let config = LogConfig {
        dir: dir.clone(),
        level: LogLevel::Warn,
    };
    let (subscriber, guard) = logging::build_subscriber(&config).expect("subscriber");
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!("info-line-dropped");
        tracing::warn!("warn-line-kept");
        tracing::error!(target: "hyper::proto", "hyper-error-kept");
    });
    drop(guard);
    let text = std::fs::read_to_string(dir.join(LOG_FILE_NAME)).expect("log file");
    assert!(!text.contains("info-line-dropped"), "{text}");
    assert!(text.contains("warn-line-kept"), "{text}");
    assert!(text.contains("hyper-error-kept"), "{text}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(LOG_FILE_NAME))
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[cfg(unix)]
#[test]
fn an_unusable_folder_is_an_error_not_a_panic() {
    let dir = scratch("unusable");
    let file = dir.join("not-a-folder");
    std::fs::write(&file, b"x").expect("file");
    let config = LogConfig {
        dir: file.join("logs"),
        level: LogLevel::Info,
    };
    let error = logging::build_subscriber(&config).err().expect("an error");
    assert_eq!(error.dir, file.join("logs"));
}
