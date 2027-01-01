//! `--print-env` end to end: the test binary runs itself as the
//! "app" with a planted environment, the libtest output around the dump plays the noisy
//! rc files, and the reader of kd-core finds every variable, minus the one the reader
//! exports for the rc files.

use std::ffi::OsString;
use std::process::Command;

use kd_shell::cli::{self, Startup};
use kd_shell::login_env::RESOLVING_ENV_VAR;

const MARKER: &str = "5f0c2a9e4b7d48a1b3c6e8f0a2d4c6e8";
/// Set for the child run only: the child test then prints the dump.
const CHILD_VAR: &str = "KD_SHELL_TEST_PRINT_ENV_CHILD";

/// In the child process: answers `--print-env` like `main` does. In a normal run: does
/// nothing.
#[test]
fn child_print_env() {
    if std::env::var_os(CHILD_VAR).is_none() {
        return;
    }
    let args = [OsString::from("--print-env"), OsString::from(MARKER)];
    let Ok(Startup::PrintEnv { marker }) = cli::parse(args) else {
        panic!("--print-env not recognized");
    };
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    cli::print_env(&marker, &mut out).expect("dump");
}

#[test]
fn the_dump_survives_noise_and_hides_the_resolving_variable() {
    let output = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "print_env::child_print_env",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_VAR, "1")
        .env(RESOLVING_ENV_VAR, "1")
        .env("KD_TEST_PATH_EXTRA", "/opt/witness/bin")
        .env("KD_TEST_MULTILINE", "line one\nline two")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run the child");
    assert!(output.status.success());
    // The libtest lines around the dump.
    assert!(String::from_utf8_lossy(&output.stdout).contains("running 1 test"));

    let env = kd_core::live::parse_env_dump(&output.stdout, MARKER).expect("dump");
    assert_eq!(env.expose("KD_TEST_PATH_EXTRA"), Some("/opt/witness/bin"));
    assert_eq!(env.expose("KD_TEST_MULTILINE"), Some("line one\nline two"));
    assert_eq!(env.expose(CHILD_VAR), Some("1"));
    assert_eq!(env.get(RESOLVING_ENV_VAR).map(|_| ()), None);
    assert!(env.expose("PATH").is_some());
}

#[test]
fn print_env_refuses_an_invalid_marker() {
    let mut out = Vec::new();
    assert!(cli::print_env("short", &mut out).is_err());
    assert!(out.is_empty());
}
