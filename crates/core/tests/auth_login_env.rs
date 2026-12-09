//! Reading the login-shell environment through `--print-env`, with a fake shell and a
//! fake app binary written as scripts.
//!
//! The fake shell takes `-i -l -c <command>` like a real one, prints rc-file noise and
//! runs the command with `/bin/sh`. Real time is used (child processes).

#![cfg(unix)]

mod auth_support;

use std::time::Duration;

use auth_support::*;
use kd_core::auth::{LoginEnvError, LoginEnvRequest, read_login_env};

/// A fake shell: rc noise on both streams, then the command (its 4th argument).
fn fake_shell(dir: &FakeDir) -> std::path::PathBuf {
    dir.script(
        "fake-shell",
        "[ \"$1\" = -i ] && [ \"$2\" = -l ] && [ \"$3\" = -c ] || exit 64\n\
         echo 'Welcome! rc files are chatty'\n\
         echo 'stderr noise' >&2\n\
         exec /bin/sh -c \"$4\"",
    )
}

/// A fake app binary in a directory whose name holds a space and a quote.
fn fake_app(dir: &FakeDir, body: &str) -> std::path::PathBuf {
    let app_dir = dir.path("My App's dir");
    std::fs::create_dir_all(&app_dir).expect("mkdir");
    let path = app_dir.join("kd-app");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

fn request(dir: &FakeDir, app_body: &str, timeout: Duration) -> LoginEnvRequest {
    LoginEnvRequest {
        shell: fake_shell(dir),
        app_binary: fake_app(dir, app_body),
        timeout,
    }
}

/// The dump the fake app prints for marker `$2`.
const DUMP: &str = "[ \"$1\" = --print-env ] || exit 65\n\
    printf '%s:begin\\000PATH=/opt/fake/bin:/usr/bin\\000SEEN_RESOLVING=%s\\000KUBETARO_RESOLVING_ENV=1\\000MULTI=a\\nb\\000%s:end\\000' \"$2\" \"$KUBETARO_RESOLVING_ENV\" \"$2\"\n\
    echo 'trailing noise'";

#[tokio::test]
async fn the_dump_is_read_through_rc_noise() {
    let dir = FakeDir::new();
    let env = read_login_env(&request(&dir, DUMP, Duration::from_secs(10)))
        .await
        .expect("environment");
    assert_eq!(env.expose("PATH"), Some("/opt/fake/bin:/usr/bin"));
    assert_eq!(env.expose("SEEN_RESOLVING"), Some("1"));
    assert_eq!(env.expose("MULTI"), Some("a\nb"));
    assert_eq!(env.expose("KUBETARO_RESOLVING_ENV"), None);
    assert_eq!(env.len(), 3);
}

/// Reads the pid that a fake script wrote into `name`.
fn read_pid(dir: &FakeDir, name: &str) -> u32 {
    std::fs::read_to_string(dir.path(name))
        .expect("pid file")
        .trim()
        .parse()
        .expect("pid")
}

/// Kills the process whose pid is in the file `path` when dropped, so that a failing
/// test leaks no process.
struct KillOnDrop(std::path::PathBuf);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(pid) = std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
        {
            // The process may already be gone (the group kill after the dump).
            let _ = std::process::Command::new("/bin/kill")
                .args(["-KILL", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

/// A fake app that writes its pid, starts a long `sleep` in its process group and
/// writes the sleeper's pid, then waits for it.
fn sleeping_app(dir: &FakeDir) -> String {
    format!(
        "echo $$ > '{}'\nsleep 600 &\necho $! > '{}'\nwait",
        dir.path("pid").display(),
        dir.path("sleeper").display()
    )
}

/// Whether both pid files of [`sleeping_app`] hold a whole line.
fn both_pids_written(dir: &FakeDir) -> bool {
    file_complete(&dir.path("pid")) && file_complete(&dir.path("sleeper"))
}

/// The end marker ends the read although a child still holds stdout: the holder lives
/// far longer than the read timeout, so a read that waited for the end of the stream
/// could only end by its own timeout, which `expect("environment")` rejects.
#[tokio::test]
async fn a_background_child_holding_stdout_does_not_block() {
    let dir = FakeDir::new();
    let holder = dir.path("holder");
    let _holder = KillOnDrop(holder.clone());
    let body = format!("sleep 300 &\necho $! > '{}'\n{DUMP}", holder.display());
    let env = read_login_env(&request(&dir, &body, Duration::from_secs(30)))
        .await
        .expect("environment");
    assert_eq!(env.expose("SEEN_RESOLVING"), Some("1"));
}

/// The read returns `Timeout` at its own timeout, not when the shell ends (the shell
/// waits 600 s), and kills the whole group, the background `sleep` included.
#[tokio::test]
async fn a_slow_shell_times_out() {
    let dir = FakeDir::new();
    let _sleeper = KillOnDrop(dir.path("sleeper"));
    let _app = KillOnDrop(dir.path("pid"));
    let request = request(&dir, &sleeping_app(&dir), Duration::from_millis(400));
    let error = tokio::time::timeout(Duration::from_secs(60), read_login_env(&request))
        .await
        .expect("returns at its own timeout, not when the shell ends")
        .expect_err("timeout");
    assert_eq!(error, LoginEnvError::Timeout { seconds: 1 });
    // Under load the timeout may come before the app wrote its pids; the group kill
    // itself is checked on every run by `a_dropped_read_kills_the_whole_group`.
    if both_pids_written(&dir) {
        let (app, sleeper) = (read_pid(&dir, "pid"), read_pid(&dir, "sleeper"));
        assert!(
            wait_until(Duration::from_secs(30), || !process_alive(app)
                && !process_alive(sleeper))
            .await
        );
    }
}

/// Dropping a read under way (the task is aborted) kills the whole group, the
/// grandchild included: the same `kill_group` as the timeout path, checked on every run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_read_kills_the_whole_group() {
    let dir = FakeDir::new();
    let _sleeper = KillOnDrop(dir.path("sleeper"));
    let _app = KillOnDrop(dir.path("pid"));
    let request = request(&dir, &sleeping_app(&dir), Duration::from_secs(60));
    let task = tokio::spawn(async move { read_login_env(&request).await });
    assert!(wait_until(Duration::from_secs(30), || both_pids_written(&dir)).await);
    let (app, sleeper) = (read_pid(&dir, "pid"), read_pid(&dir, "sleeper"));
    assert!(process_alive(app));
    assert!(process_alive(sleeper));
    task.abort();
    assert!(task.await.expect_err("aborted").is_cancelled());
    assert!(
        wait_until(Duration::from_secs(30), || !process_alive(app)
            && !process_alive(sleeper))
        .await
    );
}

#[tokio::test]
async fn missing_dump_and_missing_shell_are_errors() {
    let dir = FakeDir::new();
    let error = read_login_env(&request(&dir, "echo no dump here", Duration::from_secs(10)))
        .await
        .expect_err("no dump");
    assert_eq!(error, LoginEnvError::InvalidDump);

    let mut missing = request(&dir, DUMP, Duration::from_secs(10));
    missing.shell = dir.path("no-such-shell");
    assert_eq!(
        read_login_env(&missing).await.expect_err("no shell"),
        LoginEnvError::SpawnFailed
    );
}
