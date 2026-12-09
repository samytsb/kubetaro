//! Running a child process the way exec plugins and the login shell need it: its own
//! session and process group (`setsid`), stdin on `/dev/null`, stdout read with a cap,
//! stderr streamed line by line, a timeout that grows once the plugin turns interactive,
//! and the whole group killed on timeout, cancel or drop.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use kd_api::UnixMillis;
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::live::{AuthError, AuthProgress};

use super::sanitize::StderrScanner;
use super::{STDERR_TAIL_LINES, whole_seconds};

/// The longest stderr line kept; the rest of a longer line is dropped.
const MAX_STDERR_LINE_BYTES: usize = 4096;

/// Kills the process group of a child unless disarmed: on timeout, on cancel, and when
/// the future that runs the child is dropped (context switch).
///
/// The group is killed before the leader is reaped, so its id cannot have been reused.
/// A leader that exited by itself was reaped already: an exec plugin then disarms it (a
/// plugin that exits leaves nothing to kill), while a port-forward kills it right after
/// the reap, with no await in between, to end what kubectl left behind (a credential
/// plugin). A group id stays taken while any member of the group lives, and the moment
/// when none does is too short for the id to come round again.
pub(crate) struct GroupKill {
    leader: Option<u32>,
}

impl GroupKill {
    /// Guards the group led by the process `leader` (`Child::id`).
    pub(crate) fn new(leader: Option<u32>) -> Self {
        GroupKill { leader }
    }

    /// Kills the group now (once).
    pub(crate) fn kill_now(&mut self) {
        if let Some(leader) = self.leader.take() {
            kill_group(leader);
        }
    }

    /// The leader exited normally and was reaped: nothing to kill.
    pub(super) fn disarm(&mut self) {
        self.leader = None;
    }
}

impl Drop for GroupKill {
    fn drop(&mut self) {
        self.kill_now();
    }
}

/// Sends SIGKILL to the process group `leader` (grandchildren included).
#[cfg(unix)]
fn kill_group(leader: u32) {
    use rustix::process::{Pid, Signal, kill_process_group};
    if let Some(pid) = i32::try_from(leader).ok().and_then(Pid::from_raw) {
        // The group may already be gone; there is nothing else to do then.
        let _ = kill_process_group(pid, Signal::KILL);
    }
}

/// Without process groups, `kill_on_drop` of the child is all there is.
#[cfg(not(unix))]
fn kill_group(_leader: u32) {}

/// Starts the child in a new session (`setsid`): it leads its own process
/// group, so it is killed as a whole, and it has no controlling terminal.
///
/// A new process group alone (`setpgid`) is not enough when the app was started from a
/// terminal: the child would stay in the session of that terminal, in a background
/// group, and a plugin or an interactive login shell that opens `/dev/tty` would be
/// stopped by `SIGTTIN`/`SIGTTOU` until the timeout, or take the terminal foreground
/// away from the user's shell. In a new session, opening `/dev/tty` fails at once.
#[cfg(unix)]
pub(crate) fn own_session(command: &mut Command) {
    // The one audited `unsafe` of the crate: `pre_exec` is unsafe because its closure
    // runs in the forked child before `exec`, where only async-signal-safe calls are
    // allowed. It does not use `process_group(0)` as well, since `setsid` fails in a
    // process that already leads a group.
    #[allow(unsafe_code)]
    // SAFETY: the closure makes one `setsid` system call (async-signal-safe) and turns
    // its errno into an `io::Error`, which neither allocates nor takes a lock.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()
                .map(drop)
                .map_err(std::io::Error::from)
        });
    }
}

/// Without sessions, `kill_on_drop` of the child is all there is.
#[cfg(not(unix))]
pub(crate) fn own_session(_command: &mut Command) {}

/// Reads `reader` to the end, failing once more than `cap` bytes came.
pub(super) async fn read_capped(
    reader: Option<impl AsyncRead + Unpin>,
    cap: usize,
) -> Result<Vec<u8>, ReadError> {
    let mut out = Vec::new();
    let Some(mut reader) = reader else {
        return Ok(out);
    };
    let mut chunk = [0_u8; 8192];
    loop {
        let read = reader.read(&mut chunk).await.map_err(|_| ReadError::Io)?;
        if read == 0 {
            chunk.fill(0);
            return Ok(out);
        }
        if out.len() + read > cap {
            wipe(&mut out);
            chunk.fill(0);
            return Err(ReadError::TooLarge);
        }
        out.extend_from_slice(&chunk[..read]);
    }
}

/// Why a stream could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadError {
    /// More than the cap.
    TooLarge,
    /// A read failed.
    Io,
}

/// Overwrites a buffer that held a secret before it is dropped (best effort).
pub(super) fn wipe(buffer: &mut Vec<u8>) {
    buffer.fill(0);
    std::hint::black_box(&buffer);
    buffer.clear();
}

/// What to run for an exec plugin. Arguments and environment values are secrets.
pub(super) struct PluginCommand {
    /// The absolute program.
    pub(super) program: PathBuf,
    /// `args` of the kubeconfig.
    pub(super) args: Vec<SecretString>,
    /// The whole environment of the plugin (nothing is inherited).
    pub(super) env: Vec<(OsString, SecretString)>,
}

/// The timeouts of one run.
#[derive(Debug, Clone, Copy)]
pub(super) struct Timeouts {
    /// Until the plugin shows a URL or a device code.
    pub(super) normal: Duration,
    /// From the moment it does.
    pub(super) interactive: Duration,
}

/// Publishes the progress of one run: `Connecting` with the stderr tail, then
/// `Interactive` once a URL or a device code was seen.
pub(super) struct Reporter<'a> {
    sender: &'a watch::Sender<AuthProgress>,
    plugin: String,
    started_at: UnixMillis,
    tail: VecDeque<String>,
    url: Option<String>,
    device_code: Option<String>,
    scanner: StderrScanner,
    saw_expiry: bool,
}

impl<'a> Reporter<'a> {
    /// Publishes `Connecting` for `plugin`.
    pub(super) fn start(
        sender: &'a watch::Sender<AuthProgress>,
        plugin: &str,
        started_at: UnixMillis,
    ) -> Self {
        let reporter = Reporter {
            sender,
            plugin: plugin.to_string(),
            started_at,
            tail: VecDeque::new(),
            url: None,
            device_code: None,
            scanner: StderrScanner::default(),
            saw_expiry: false,
        };
        reporter.publish();
        reporter
    }

    /// Whether a stderr line said that the login of the plugin expired (an SSO session
    /// to renew), see [`says_login_expired`].
    pub(super) fn saw_expiry(&self) -> bool {
        self.saw_expiry
    }

    /// The last sanitized stderr lines of this run (at most [`STDERR_TAIL_LINES`]), for
    /// the `Failed` state of a run that fails.
    pub(super) fn stderr_tail(&self) -> Vec<String> {
        self.tail.iter().cloned().collect()
    }

    /// Whether a URL or a device code was seen.
    fn is_interactive(&self) -> bool {
        self.url.is_some() || self.device_code.is_some()
    }

    /// Takes one raw stderr line; returns whether the run just turned interactive.
    fn line(&mut self, raw: &[u8]) -> bool {
        let was_interactive = self.is_interactive();
        let scanned = self.scanner.scan(&String::from_utf8_lossy(raw));
        if self.url.is_none() {
            self.url = scanned.url;
        }
        if self.device_code.is_none() {
            self.device_code = scanned.device_code;
        }
        if let Some(text) = scanned.text {
            self.saw_expiry |= says_login_expired(&text);
            if self.tail.len() == STDERR_TAIL_LINES {
                self.tail.pop_front();
            }
            self.tail.push_back(text);
        }
        self.publish();
        !was_interactive && self.is_interactive()
    }

    /// Sends the current state.
    fn publish(&self) {
        let stderr_tail = self.stderr_tail();
        let progress = if self.is_interactive() {
            AuthProgress::Interactive {
                plugin: self.plugin.clone(),
                url: self.url.clone(),
                device_code: self.device_code.clone(),
                stderr_tail,
            }
        } else {
            AuthProgress::Connecting {
                plugin: Some(self.plugin.clone()),
                started_at: self.started_at,
                stderr_tail,
            }
        };
        self.sender.send_replace(progress);
    }
}

/// Messages of real plugins whose login expired: AWS SSO, gcloud, Azure (AADSTS70043 and
/// AADSTS700082 are expired refresh tokens), and generic ones. Compared in lower case.
const LOGIN_EXPIRED_PATTERNS: [&str; 12] = [
    "token has expired",
    "token is expired",
    "session associated with this profile has expired",
    "session has expired",
    "reauthentication required",
    "re-authentication required",
    "gcloud auth login",
    "aadsts70043",
    "aadsts700082",
    "az login",
    "refresh token",
    "expiredtoken",
];

/// Whether a sanitized stderr line says that the login of the plugin expired, so that a
/// non-zero exit is reported as `auth.credentials_expired` with the login command
/// rather than as `auth.plugin_failed`.
pub(super) fn says_login_expired(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    LOGIN_EXPIRED_PATTERNS
        .iter()
        .any(|pattern| line.contains(pattern))
}

/// Reads stderr line by line into the reporter; flags `interactive` the first time a
/// URL or a device code shows up. Never fails: a read error ends the stream.
async fn stream_stderr(
    stderr: Option<impl AsyncRead + Unpin>,
    reporter: &mut Reporter<'_>,
    interactive: &watch::Sender<bool>,
) {
    let Some(mut stderr) = stderr else {
        return;
    };
    let mut line = Vec::new();
    let mut overlong = false;
    let mut chunk = [0_u8; 4096];
    loop {
        let read = match stderr.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        for &byte in &chunk[..read] {
            if byte == b'\n' {
                if reporter.line(&line) {
                    interactive.send_replace(true);
                }
                line.clear();
                overlong = false;
            } else if line.len() < MAX_STDERR_LINE_BYTES {
                line.push(byte);
            } else if !overlong {
                overlong = true;
            }
        }
    }
    if !line.is_empty() && reporter.line(&line) {
        interactive.send_replace(true);
    }
    chunk.fill(0);
}

/// How a run ended without an exit status.
enum Interrupted {
    Timeout(Duration),
    Cancelled,
    Output,
    Wait,
}

/// Runs an exec plugin and returns its stdout once it exited with status 0.
///
/// The caller wipes the returned buffer once parsed. On timeout, cancel, oversized
/// output, or when this future is dropped, the whole process group is killed.
pub(super) async fn run_plugin(
    command: &PluginCommand,
    plugin: &str,
    timeouts: Timeouts,
    reporter: &mut Reporter<'_>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, AuthError> {
    let mut process = Command::new(&command.program);
    process
        .args(command.args.iter().map(|arg| arg.expose_secret()))
        .env_clear()
        .envs(
            command
                .env
                .iter()
                .map(|(name, value)| (name.as_os_str(), value.expose_secret())),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    own_session(&mut process);
    let mut child = process
        .spawn()
        .map_err(|error| spawn_error(&error, plugin))?;
    let mut group = GroupKill::new(child.id());
    let result = supervise(&mut child, timeouts, reporter, cancel).await;
    match result {
        Ok((stdout, status)) => {
            group.disarm();
            if status.success() {
                Ok(stdout)
            } else {
                let mut stdout = stdout;
                wipe(&mut stdout);
                Err(AuthError::PluginFailed {
                    plugin: plugin.to_string(),
                    exit_code: status.code(),
                })
            }
        }
        Err(interrupted) => {
            group.kill_now();
            Err(match interrupted {
                Interrupted::Timeout(limit) => AuthError::PluginTimeout {
                    plugin: plugin.to_string(),
                    seconds: whole_seconds(limit),
                },
                Interrupted::Cancelled => AuthError::PluginCancelled {
                    plugin: plugin.to_string(),
                },
                Interrupted::Output => AuthError::PluginInvalidOutput {
                    plugin: plugin.to_string(),
                },
                Interrupted::Wait => AuthError::PluginFailed {
                    plugin: plugin.to_string(),
                    exit_code: None,
                },
            })
        }
    }
}

/// Waits for the child, its stdout and its stderr, under the timeouts and the cancel
/// token.
async fn supervise(
    child: &mut Child,
    timeouts: Timeouts,
    reporter: &mut Reporter<'_>,
    cancel: &CancellationToken,
) -> Result<(Vec<u8>, ExitStatus), Interrupted> {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (interactive_tx, mut interactive_rx) = watch::channel(false);
    let work = async {
        let output = async {
            read_capped(stdout, super::MAX_PLUGIN_OUTPUT_BYTES)
                .await
                .map_err(|_| Interrupted::Output)
        };
        let errors = async {
            stream_stderr(stderr, reporter, &interactive_tx).await;
            Ok(())
        };
        let exit = async { child.wait().await.map_err(|_| Interrupted::Wait) };
        let (stdout, (), status) = tokio::try_join!(output, errors, exit)?;
        Ok((stdout, status))
    };
    tokio::pin!(work);
    let mut limit = timeouts.normal;
    let mut deadline = Instant::now() + limit;
    let mut extended = false;
    loop {
        tokio::select! {
            result = &mut work => return result,
            () = tokio::time::sleep_until(deadline) => return Err(Interrupted::Timeout(limit)),
            () = cancel.cancelled() => return Err(Interrupted::Cancelled),
            changed = interactive_rx.changed(), if !extended => {
                extended = true;
                if changed.is_ok() && *interactive_rx.borrow() {
                    limit = timeouts.interactive;
                    deadline = Instant::now() + limit;
                }
            }
        }
    }
}

/// The error of a plugin that could not be started.
fn spawn_error(error: &std::io::Error, plugin: &str) -> AuthError {
    match error.kind() {
        std::io::ErrorKind::NotFound => AuthError::PluginNotFound {
            plugin: plugin.to_string(),
            path_source: None,
        },
        // 126 is what a shell reports for a program it cannot execute.
        std::io::ErrorKind::PermissionDenied => AuthError::PluginFailed {
            plugin: plugin.to_string(),
            exit_code: Some(126),
        },
        _ => AuthError::PluginFailed {
            plugin: plugin.to_string(),
            exit_code: None,
        },
    }
}
