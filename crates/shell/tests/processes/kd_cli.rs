//! The `kd` command line, run as a process: `kd contexts` on the fixture kubeconfig
//! (no network), the `--print-env` dump, and `kd probe` refusing to start without an
//! explicit `--context`. `HOME` is a temp folder and `KUBECONFIG` is removed, so no real
//! kubeconfig can ever be read.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kd_shell::lock::InstanceLock;
use kd_shell::migration::OLD_APP_DIR_NAME;
use kd_shell::settings::{self, AppDirs};

/// The fixture kubeconfig of the live host tests.
fn kubeconfig() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/live/kubeconfig.yaml")
}

/// Runs `kd` with `args`, a temp `HOME` and no `KUBECONFIG`.
fn kd(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kd"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("kd runs")
}

/// The app folders of `home` as `kd` computes them (no `XDG_*` variable: `kd` runs with
/// a cleared environment), and the settings and data folders of the old name.
fn app_folders(home: &Path) -> (AppDirs, PathBuf, PathBuf) {
    let new = settings::app_dirs(home, |_| None);
    let old_config = new.config.with_file_name(OLD_APP_DIR_NAME);
    let old_data = new.data.with_file_name(OLD_APP_DIR_NAME);
    (new, old_config, old_data)
}

/// Writes `text` at `path`, its folder created.
fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    std::fs::write(path, text).expect("write");
}

/// `kd contexts` on the fixture kubeconfig: the explicit flag keeps the login shell out.
fn contexts(home: &Path) -> Output {
    let fixture = kubeconfig();
    kd(
        home,
        &[
            "contexts",
            "--kubeconfig",
            fixture.to_str().expect("UTF-8 path"),
        ],
    )
}

#[test]
fn the_app_folders_of_the_old_name_move_before_the_settings_are_read() {
    let home = tempfile::tempdir().expect("temp home");
    let (new, old_config, old_data) = app_folders(home.path());
    // A settings file the app refuses: its warning names the file that was read.
    let refused = "namespace_cap = \"many\"\n";
    write(&old_config.join("settings.toml"), refused);
    write(&old_data.join("install.key"), "old-install-key");

    let output = contexts(home.path());
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("note: app folders renamed"), "{text}");
    let warning = format!("warning: {} is invalid", new.settings_file().display());
    assert!(text.contains(&warning), "{text}");
    assert_eq!(
        std::fs::read_to_string(new.settings_file()).expect("settings"),
        refused
    );
    assert_eq!(
        std::fs::read_to_string(new.install_key_file()).expect("install key"),
        "old-install-key"
    );
    assert!(!old_config.exists() && !old_data.exists());
}

#[test]
fn an_older_build_running_keeps_its_folders_and_nothing_new_is_made() {
    let home = tempfile::tempdir().expect("temp home");
    let (new, old_config, old_data) = app_folders(home.path());
    write(&old_config.join("settings.toml"), "namespace_cap = 80\n");
    let lock_name = new.lock_file();
    let lock_name = lock_name.file_name().expect("lock file name");
    let _running = InstanceLock::acquire(&old_data.join(lock_name)).expect("old build's lock");

    let output = contexts(home.path());
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("note: an older build holds"), "{text}");
    assert_eq!(
        std::fs::read_to_string(old_config.join("settings.toml")).expect("settings"),
        "namespace_cap = 80\n"
    );
    for folder in [&new.config, &new.data, &new.cache, &new.logs] {
        assert!(!folder.exists(), "{}", folder.display());
    }
}

#[test]
fn contexts_lists_the_merged_contexts_without_network() {
    let home = tempfile::tempdir().expect("temp home");
    let fixture = kubeconfig();
    let output = kd(
        home.path(),
        &[
            "contexts",
            "--kubeconfig",
            fixture.to_str().expect("UTF-8 path"),
        ],
    );
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8 output");
    let line = |name: &str| {
        text.lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("no line for {name} in\n{text}"))
            .to_string()
    };
    let current = line("kind-s1");
    assert!(current.starts_with("* kind-s1"), "{current}");
    assert!(current.contains("k8s.test:6443"), "{current}");
    assert!(current.contains("exec: kd-fake-plugin"), "{current}");
    assert!(current.contains("payments"), "{current}");
    let eks = line("arn:aws:eks");
    assert!(eks.contains("token"), "{eks}");
    assert!(
        eks.split_whitespace().any(|word| word == "payments"),
        "{eks}"
    );
    assert!(line("legacy-oidc").contains("oidc (unsupported)"));
    // Never a credential.
    assert!(!text.contains("kd-witness"), "{text}");
}

#[test]
fn a_missing_kubeconfig_flag_is_an_error() {
    let home = tempfile::tempdir().expect("temp home");
    let missing = home.path().join("missing.yaml");
    let output = kd(
        home.path(),
        &[
            "contexts",
            "--kubeconfig",
            missing.to_str().expect("UTF-8 path"),
        ],
    );
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("auth.kubeconfig_not_found"), "{text}");
}

#[test]
fn probe_refuses_to_start_without_an_explicit_context() {
    let home = tempfile::tempdir().expect("temp home");
    let fixture = kubeconfig();
    let output = kd(
        home.path(),
        &[
            "probe",
            "--kubeconfig",
            fixture.to_str().expect("UTF-8 path"),
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("--context"), "{text}");
    // Nothing was started: no app folder was created in the home.
    assert!(
        std::fs::read_dir(home.path())
            .expect("home")
            .next()
            .is_none()
    );
}

#[test]
fn print_env_answers_the_login_shell_reader() {
    let home = tempfile::tempdir().expect("temp home");
    let marker = "0123456789abcdef0123456789abcdef";
    for args in [vec!["--print-env", marker], vec!["print-env", marker]] {
        let output = kd(home.path(), &args);
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.starts_with(&format!("{marker}:begin\0")), "{text:?}");
        assert!(text.ends_with(&format!("{marker}:end\0")), "{text:?}");
        assert!(text.contains("HOME="), "{text:?}");
    }
}
