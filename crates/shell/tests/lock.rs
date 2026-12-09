//! The single-instance lock: one holder at a time, released on drop, a relaunched process
//! can wait for it, and each failure has its code and a French sentence.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kd_api::Code;
use kd_catalog::Catalog;
use kd_shell::lock::{InstanceLock, LockError};

/// A fresh folder for `name` under the cargo test temp folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("kd-shell-lock")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn one_instance_holds_the_lock_until_it_drops() {
    let path = scratch("held").join("data").join("instance.lock");
    let first = InstanceLock::acquire(&path).expect("first lock");
    assert_eq!(first.path(), path);
    let pid = std::fs::read_to_string(&path).expect("lock file");
    assert_eq!(pid.trim(), std::process::id().to_string());

    let second = InstanceLock::acquire(&path).expect_err("second lock");
    assert_eq!(second, LockError::AlreadyHeld { path: path.clone() });
    assert_eq!(second.code(), Code::StoreLocked);
    // The failed attempt did not empty the file of the holder.
    assert_eq!(std::fs::read_to_string(&path).expect("lock file"), pid);

    drop(first);
    let again = InstanceLock::acquire(&path).expect("lock after drop");
    drop(again);
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_gives_permission_denied() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("read-only");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let probe = dir.join("probe");
    if std::fs::write(&probe, b"x").is_ok() {
        // Running as root: permissions are not enforced, nothing to check.
        let _ = std::fs::remove_file(&probe);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        return;
    }
    let path = dir.join("data").join("instance.lock");
    let error = InstanceLock::acquire(&path).expect_err("read-only folder");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    assert_eq!(
        error,
        LockError::Io {
            path: path.clone(),
            permission_denied: true
        }
    );
    assert_eq!(error.code(), Code::StorePermissionDenied);
}

#[test]
fn every_lock_error_renders_with_its_path() {
    let catalog = Catalog::french_utc();
    let path = PathBuf::from("/data/kubetaro/instance.lock");
    for error in [
        LockError::AlreadyHeld { path: path.clone() },
        LockError::Io {
            path: path.clone(),
            permission_denied: true,
        },
        LockError::Io {
            path: path.clone(),
            permission_denied: false,
        },
    ] {
        let text = catalog.message(error.code(), &error.params(), 0);
        assert!(text.contains("/data/kubetaro/instance.lock"), "{text}");
        assert!(!text.contains('{'), "{text}");
    }
}

#[test]
fn a_relaunched_process_waits_for_the_old_one() {
    let path = scratch("relaunch").join("data").join("instance.lock");
    let old = InstanceLock::acquire(&path).expect("old process");
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(old);
    });
    let new = InstanceLock::acquire_waiting(&path, Duration::from_secs(5)).expect("new process");
    release.join().expect("release thread");
    drop(new);
}

#[test]
fn waiting_gives_up_after_the_timeout() {
    let path = scratch("wait-timeout").join("instance.lock");
    let held = InstanceLock::acquire(&path).expect("holder");
    let started = Instant::now();
    let error =
        InstanceLock::acquire_waiting(&path, Duration::from_millis(150)).expect_err("still held");
    assert!(started.elapsed() >= Duration::from_millis(150));
    assert_eq!(error, LockError::AlreadyHeld { path: path.clone() });
    drop(held);
}

#[cfg(unix)]
#[test]
fn the_data_folder_is_created_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("private");
    let path = root.join("data").join("instance.lock");
    let lock = InstanceLock::acquire(&path).expect("lock");
    for folder in [root.join("data"), root.clone()] {
        let mode = std::fs::metadata(&folder)
            .expect("folder")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "{}", folder.display());
    }
    drop(lock);
}
