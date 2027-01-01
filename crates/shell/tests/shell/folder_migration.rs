//! The move of the app folders from the old name (`kd_shell::migration`), on folders
//! under the cargo test temp folder: never the real app folders.

use std::path::{Path, PathBuf};

use kd_shell::lock::InstanceLock;
use kd_shell::migration::{self, Migration, OLD_APP_DIR_NAME};
use kd_shell::settings::{self, APP_DIR_NAME, AppDirs};

/// A fresh folder for `name` under the cargo test temp folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("kd-shell-folder-migration")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

/// The new and the old folders with the macOS layout under `root`: settings and data in
/// one folder.
fn one_folder(root: &Path) -> (AppDirs, AppDirs) {
    let dirs = |name: &str| {
        let support = root.join("Application Support").join(name);
        AppDirs {
            config: support.clone(),
            data: support,
            cache: root.join("Caches").join(name),
            logs: root.join("Logs").join(name),
        }
    };
    (dirs(APP_DIR_NAME), dirs(OLD_APP_DIR_NAME))
}

/// The new and the old folders with the XDG layout under `root`: settings and data
/// apart.
fn two_folders(root: &Path) -> (AppDirs, AppDirs) {
    let dirs = |name: &str| AppDirs {
        config: root.join("config").join(name),
        data: root.join("share").join(name),
        cache: root.join("cache").join(name),
        logs: root.join("state").join(name).join("logs"),
    };
    (dirs(APP_DIR_NAME), dirs(OLD_APP_DIR_NAME))
}

/// Writes `text` at `path`, its folder created.
fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    std::fs::write(path, text).expect("write");
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("read")
}

/// The files of an app folder of the old name: the user's settings and what the app wrote.
fn fill_old(dirs: &AppDirs) {
    write(&dirs.settings_file(), "namespace_cap = 80\n");
    write(&dirs.preferences_file(), "language = \"fr\"\n");
    write(&dirs.approvals_file(), "approved = []\n");
    write(&dirs.install_key_file(), "old-install-key");
    write(&dirs.cache.join("CACHEDIR.TAG"), "old cache");
    write(&dirs.logs.join("old.log"), "old log");
}

#[test]
fn the_names_are_the_new_and_the_old_one() {
    assert_eq!(APP_DIR_NAME, "kubetaro");
    assert_eq!(OLD_APP_DIR_NAME, "k8s-desktop");
}

#[test]
fn only_the_old_folder_moves_to_the_new_name() {
    let root = scratch("only-old");
    let (new, old) = one_folder(&root);
    fill_old(&old);

    let (dirs, done) = migration::migrate(&new, &old);
    assert_eq!(done, Migration::Moved);
    assert_eq!(dirs, new);
    assert!(!old.config.exists());
    assert_eq!(read(&new.settings_file()), "namespace_cap = 80\n");
    assert_eq!(read(&new.preferences_file()), "language = \"fr\"\n");
    assert_eq!(read(&new.approvals_file()), "approved = []\n");
    assert_eq!(read(&new.install_key_file()), "old-install-key");
    // The cache and the logs do not move: the old ones stay, the new ones do not exist yet.
    assert_eq!(read(&old.cache.join("CACHEDIR.TAG")), "old cache");
    assert_eq!(read(&old.logs.join("old.log")), "old log");
    assert!(!new.cache.exists() && !new.logs.exists());

    // The next launch finds the new folder: nothing to do.
    assert_eq!(
        migration::migrate(&new, &old),
        (new.clone(), Migration::Nothing)
    );
    let line = Migration::Moved.line().expect("a line");
    assert!(
        line.contains(OLD_APP_DIR_NAME) && line.contains(APP_DIR_NAME),
        "{line}"
    );
}

#[test]
fn an_existing_new_folder_wins_and_the_old_one_is_untouched() {
    let root = scratch("both");
    let (new, old) = one_folder(&root);
    fill_old(&old);
    write(&new.settings_file(), "namespace_cap = 30\n");

    let (dirs, done) = migration::migrate(&new, &old);
    assert_eq!(done, Migration::Nothing);
    assert_eq!(dirs, new);
    assert_eq!(read(&new.settings_file()), "namespace_cap = 30\n");
    assert!(!new.install_key_file().exists());
    assert_eq!(read(&old.settings_file()), "namespace_cap = 80\n");
    assert_eq!(read(&old.install_key_file()), "old-install-key");
    assert_eq!(Migration::Nothing.line(), None);
}

#[test]
fn a_first_launch_moves_and_creates_nothing() {
    let root = scratch("neither");
    let (new, old) = one_folder(&root);

    let (dirs, done) = migration::migrate(&new, &old);
    assert_eq!(done, Migration::Nothing);
    assert_eq!(dirs, new);
    for folder in [&new.config, &new.cache, &new.logs, &old.config] {
        assert!(!folder.exists(), "{}", folder.display());
    }
    // The folders are created later, as on any first launch.
    dirs.create_all().expect("create the folders");
    assert!(new.config.is_dir() && new.cache.is_dir() && new.logs.is_dir());
    assert!(!old.config.exists());
}

#[test]
fn an_old_build_holding_its_lock_keeps_the_old_folders_for_this_run() {
    let root = scratch("old-lock-held");
    let (new, old) = one_folder(&root);
    fill_old(&old);
    let running = InstanceLock::acquire(&old.lock_file()).expect("the old build's lock");

    let (dirs, done) = migration::migrate(&new, &old);
    assert_eq!(done, Migration::OldInUse);
    assert_eq!(dirs, old);
    assert!(!new.config.exists(), "nothing is created");
    assert_eq!(read(&old.settings_file()), "namespace_cap = 80\n");
    assert_eq!(read(&old.install_key_file()), "old-install-key");
    let line = Migration::OldInUse.line().expect("a line");
    assert!(line.contains("used for this run"), "{line}");

    // Once the old build quits, a later launch moves the folder.
    drop(running);
    let (dirs, done) = migration::migrate(&new, &old);
    assert_eq!(done, Migration::Moved);
    assert_eq!(dirs, new);
    assert_eq!(read(&new.install_key_file()), "old-install-key");
}

#[test]
fn another_new_build_moving_the_folders_meanwhile_is_not_an_older_build() {
    let root = scratch("moved-meanwhile");
    let (new, old) = one_folder(&root);
    fill_old(&old);
    // Another new build: it holds the old lock, renames the folder, then lets go.
    let moving = InstanceLock::acquire(&old.lock_file()).expect("the other build's lock");
    let (from, to) = (old.config.clone(), new.config.clone());
    let other = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::rename(&from, &to).expect("the other build moves the folder");
        drop(moving);
    });

    let (dirs, done) = migration::migrate(&new, &old);
    other.join().expect("the other build");
    assert_eq!(done, Migration::Nothing);
    assert_eq!(dirs, new);
    assert_eq!(read(&new.settings_file()), "namespace_cap = 80\n");
    assert_eq!(read(&new.install_key_file()), "old-install-key");
    // No folder of the old name is left or made again.
    assert!(!old.config.exists());
}

#[cfg(unix)]
#[test]
fn a_rename_that_fails_keeps_the_old_folders_for_this_run() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("rename-fails");
    let (new, old) = one_folder(&root);
    fill_old(&old);
    // A parent folder that cannot be written: the rename is refused.
    let parent = root.join("Application Support");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let probe = parent.join("probe");
    if std::fs::write(&probe, b"x").is_ok() {
        // Running as root: permissions are not enforced, nothing to check.
        let _ = std::fs::remove_file(&probe);
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).expect("chmod");
        return;
    }

    let (dirs, done) = migration::migrate(&new, &old);
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    assert_eq!(
        done,
        Migration::Failed(std::io::ErrorKind::PermissionDenied)
    );
    assert_eq!(dirs, old);
    assert!(!new.config.exists());
    assert_eq!(read(&old.settings_file()), "namespace_cap = 80\n");
    // The line names the error kind, never a file content.
    let line = done.line().expect("a line");
    assert!(line.contains("permission denied"), "{line}");
    assert!(
        !line.contains("namespace_cap") && !line.contains("old-install-key"),
        "{line}"
    );
}

#[test]
fn settings_and_data_in_two_folders_move_each_once() {
    let root = scratch("two-folders");
    let (new, old) = two_folders(&root);
    fill_old(&old);

    let (dirs, done) = migration::migrate(&new, &old);
    assert_eq!(done, Migration::Moved);
    assert_eq!(dirs, new);
    assert!(!old.config.exists() && !old.data.exists());
    assert_eq!(read(&new.settings_file()), "namespace_cap = 80\n");
    assert_eq!(read(&new.preferences_file()), "language = \"fr\"\n");
    assert_eq!(read(&new.approvals_file()), "approved = []\n");
    assert_eq!(read(&new.install_key_file()), "old-install-key");
    assert!(old.cache.is_dir() && old.logs.is_dir());

    // Only the data folder left to move (the settings one moved already): it moves, and
    // the new settings folder is kept as it is.
    let root = scratch("two-folders-half");
    let (new, old) = two_folders(&root);
    fill_old(&old);
    write(&new.settings_file(), "namespace_cap = 30\n");
    let (dirs, done) = migration::migrate(&new, &old);
    assert_eq!(done, Migration::Moved);
    assert_eq!(dirs, new);
    assert_eq!(read(&new.settings_file()), "namespace_cap = 30\n");
    assert_eq!(read(&old.settings_file()), "namespace_cap = 80\n");
    assert_eq!(read(&new.install_key_file()), "old-install-key");
    assert!(!old.data.exists());
}

#[cfg(unix)]
#[test]
fn files_keep_their_modes() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path| {
        std::fs::metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777
    };
    let root = scratch("modes");
    let (new, old) = one_folder(&root);
    fill_old(&old);
    std::fs::set_permissions(&old.config, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let key = old.install_key_file();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    let settings_file = old.settings_file();
    std::fs::set_permissions(&settings_file, std::fs::Permissions::from_mode(0o644))
        .expect("chmod");

    assert_eq!(migration::migrate(&new, &old).1, Migration::Moved);
    assert_eq!(mode(&new.config), 0o700);
    assert_eq!(mode(&new.install_key_file()), 0o600);
    assert_eq!(mode(&new.settings_file()), 0o644);
}

#[test]
fn the_folders_of_a_home_move_from_the_old_name() {
    let home = scratch("home");
    let env = |_: &str| None;
    let new = settings::app_dirs(&home, env);
    let old_config = new.config.with_file_name(OLD_APP_DIR_NAME);
    let old_data = new.data.with_file_name(OLD_APP_DIR_NAME);
    write(&old_config.join("settings.toml"), "namespace_cap = 80\n");
    write(&old_data.join("install.key"), "old-install-key");

    let (dirs, done) = migration::app_dirs_moved(&home, env);
    assert_eq!(done, Migration::Moved);
    assert_eq!(dirs, new);
    assert!(dirs.config.ends_with(APP_DIR_NAME));
    assert_eq!(read(&dirs.settings_file()), "namespace_cap = 80\n");
    assert_eq!(read(&dirs.install_key_file()), "old-install-key");
    assert!(!old_config.exists() && !old_data.exists());
}
