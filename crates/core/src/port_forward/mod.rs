//! One port-forward: `kubectl port-forward` run as a managed child process.
//!
//! - The command is an argument list, never a shell line ([`forward_args`]): the
//!   context, the namespace and the object go in as `--context=`, `--namespace=` and
//!   `<type>/<name>`, and kubectl listens on `127.0.0.1` only (`--address=127.0.0.1`).
//!   A value that kubectl could read as a flag (`-x`), or that holds a NUL or a line
//!   break, is refused.
//! - The child gets the resolved environment only (`env_clear`), its own session and
//!   process group (`setsid`, as exec plugins), stdin on `/dev/null`, and its whole group
//!   is killed when the forward stops, when its future is dropped (the host went away)
//!   and at quit ([`kill_all`]).
//! - stdout is read line by line and dropped; the first
//!   `Forwarding from 127.0.0.1:<local> -> ` line makes the forward active. stderr is
//!   sanitized as the stderr of exec plugins, cut at [`STDERR_LINE_CHARS`] characters,
//!   and its last [`STDERR_KEPT`] lines are kept for the failed state. A line that says
//!   `lost connection` ends the forward: there is no reconnection.
//!
//! Nothing here logs: the host logs one line per start, stop and failure, never an
//! environment value, the argument list or stderr.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use kd_api::codes::param;
use kd_api::port_forward::{ForwardKind, MAX_PORTS, valid_local, valid_remote};
use kd_api::{Code, Params};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

use crate::auth::process::{GroupKill, own_session};
use crate::auth::sanitize::StderrScanner;
use crate::live::ResolvedEnv;

/// The stop signal of a forward (re-exported so that the host needs no other crate).
pub use tokio_util::sync::CancellationToken;

/// How long kubectl has to print its `Forwarding from` line.
pub const START_TIMEOUT: Duration = Duration::from_secs(30);

/// The stderr lines kept for the failed state.
pub const STDERR_KEPT: usize = 6;

/// The longest stderr line kept, in characters; the rest is dropped.
pub const STDERR_LINE_CHARS: usize = 300;

/// The longest line read from stdout or stderr, in bytes; the rest is dropped.
const MAX_LINE_BYTES: usize = 4096;

/// How long the stderr of a child that exited is still read (a line written just
/// before the exit), after its group was killed.
const DRAIN_AFTER_EXIT: Duration = Duration::from_millis(500);

/// The longest valid port name (`IANA_SVC_NAME`).
const MAX_PORT_NAME: usize = 15;

/// What a forward targets, as the dialog showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardTarget {
    /// The full context name.
    pub context: String,
    /// The namespace of the object.
    pub namespace: String,
    /// The kind of the object.
    pub kind: ForwardKind,
    /// The name of the object.
    pub name: String,
    /// The port on `127.0.0.1`.
    pub local: u16,
    /// The port of the object.
    pub remote: u16,
}

/// A target that cannot go on a kubectl command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidTarget;

/// The kubectl arguments of a forward, in this order: `--context=<ctx>`,
/// `--namespace=<ns>`, `port-forward`, `--address=127.0.0.1`, `<type>/<name>`,
/// `<local>:<remote>`.
///
/// Refused: an empty value, a value that starts with `-`, a value with a NUL, a line
/// break or a carriage return, a name with a `/`, a local port under 1024 and a remote
/// port 0.
pub fn forward_args(target: &ForwardTarget) -> Result<Vec<String>, InvalidTarget> {
    let safe = |value: &str| {
        !value.is_empty() && !value.starts_with('-') && !value.contains(['\0', '\n', '\r'])
    };
    if !safe(&target.context)
        || !safe(&target.namespace)
        || !safe(&target.name)
        || target.name.contains('/')
        || !valid_local(target.local)
        || !valid_remote(target.remote)
    {
        return Err(InvalidTarget);
    }
    Ok(vec![
        format!("--context={}", target.context),
        format!("--namespace={}", target.namespace),
        "port-forward".to_string(),
        "--address=127.0.0.1".to_string(),
        format!("{}/{}", target.kind.kubectl_type(), target.name),
        format!("{}:{}", target.local, target.remote),
    ])
}

/// The TCP ports `object` declares, in declaration order, each once, at most
/// [`MAX_PORTS`]: `spec.ports[].port` of a Service, the `containerPort` of the
/// containers of a Pod (of its template for a Deployment or a StatefulSet). A port with
/// another protocol (UDP, SCTP) is left out; a name is kept only when it is a valid
/// port name.
pub fn declared_ports(kind: ForwardKind, object: &Value) -> Vec<(u16, Option<String>)> {
    let entries: Vec<&Value> = match kind {
        ForwardKind::Service => array(object.pointer("/spec/ports")).collect(),
        ForwardKind::Pod => container_ports(object.pointer("/spec/containers")),
        ForwardKind::Deployment | ForwardKind::StatefulSet => {
            container_ports(object.pointer("/spec/template/spec/containers"))
        }
    };
    let field = if kind == ForwardKind::Service {
        "port"
    } else {
        "containerPort"
    };
    let mut ports: Vec<(u16, Option<String>)> = Vec::new();
    for entry in entries {
        let tcp = match entry.get("protocol") {
            None | Some(Value::Null) => true,
            Some(protocol) => protocol.as_str() == Some("TCP"),
        };
        let port = entry
            .get(field)
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| valid_remote(*port));
        let Some(port) = port.filter(|_| tcp) else {
            continue;
        };
        if ports.iter().any(|(known, _)| *known == port) {
            continue;
        }
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| valid_port_name(name))
            .map(str::to_string);
        ports.push((port, name));
        if ports.len() == MAX_PORTS {
            break;
        }
    }
    ports
}

/// The items of a JSON array (none when it is not one).
fn array(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

/// The `ports` entries of every container of `containers`.
fn container_ports(containers: Option<&Value>) -> Vec<&Value> {
    array(containers)
        .flat_map(|container| array(container.get("ports")))
        .collect()
}

/// Whether `name` is a valid port name: 1 to 15 characters of `a-z`, `0-9` and `-`.
fn valid_port_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PORT_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// What to run for a forward. Environment values are secrets.
pub struct ForwardCommand {
    /// The absolute path of kubectl.
    pub program: PathBuf,
    /// [`forward_args`].
    pub args: Vec<String>,
    /// The whole environment of kubectl (nothing is inherited).
    pub env: Vec<(OsString, SecretString)>,
}

impl ForwardCommand {
    /// `program` with `args` and every variable of `env`, with `path` as `PATH` and
    /// `kubeconfig` as `KUBECONFIG` (each removed when `None`).
    pub fn new(
        program: PathBuf,
        args: Vec<String>,
        env: &ResolvedEnv,
        path: Option<OsString>,
        kubeconfig: Option<OsString>,
    ) -> Self {
        let mut vars: Vec<(OsString, SecretString)> = env
            .iter_exposed()
            .filter(|(name, _)| *name != "PATH" && *name != "KUBECONFIG")
            .map(|(name, value)| (OsString::from(name), SecretString::from(value)))
            .collect();
        for (name, value) in [("PATH", path), ("KUBECONFIG", kubeconfig)] {
            if let Some(value) = value {
                vars.push((
                    OsString::from(name),
                    SecretString::from(value.to_string_lossy().into_owned()),
                ));
            }
        }
        ForwardCommand {
            program,
            args,
            env: vars,
        }
    }
}

impl std::fmt::Debug for ForwardCommand {
    /// The program only: the arguments name the cluster and the environment holds
    /// secrets.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ForwardCommand")
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

/// How a forward ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardEnd {
    /// Its stop token was cancelled.
    Stopped,
    /// It ended by itself, never listened, or could not start.
    Failed {
        /// `port_forward.lost_connection`, `.local_port_busy`, `.exited`,
        /// `.start_timeout` or `.spawn_failed`.
        code: Code,
        /// Its parameters.
        params: Params,
        /// The exit code, when kubectl exited by itself.
        exit_code: Option<i32>,
        /// The signal, when kubectl was killed by one.
        signal: Option<i32>,
        /// The last sanitized stderr lines.
        stderr: Vec<String>,
    },
}

/// The pids of the forwards that run in this process (the leaders of their groups).
static RUNNING: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Keeps the pid of a running forward in [`RUNNING`] until dropped.
struct Registered {
    pid: Option<u32>,
}

impl Registered {
    fn new(pid: Option<u32>) -> Self {
        if let Some(pid) = pid {
            RUNNING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(pid);
        }
        Registered { pid }
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        if let Some(pid) = self.pid.take() {
            RUNNING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|known| *known != pid);
        }
    }
}

/// Kills the process group of every forward of this process (quit, relaunch after a
/// panic); returns how many there were. Their futures then end as failed.
///
/// Without process groups (Windows) it kills nothing: there kubectl ends only on Stop
/// (the kill of the leader) or when the future of its forward is dropped (a context
/// switch, the host stopping).
pub fn kill_all() -> usize {
    let pids: Vec<u32> =
        std::mem::take(&mut *RUNNING.lock().unwrap_or_else(PoisonError::into_inner));
    for pid in &pids {
        GroupKill::new(Some(*pid)).kill_now();
    }
    pids.len()
}

/// Whether `port` can be bound on `127.0.0.1` now.
pub fn port_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// A port the system gives as free on `127.0.0.1` now.
pub fn free_port() -> Option<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
    Some(listener.local_addr().ok()?.port())
}

/// Whether a stdout line of kubectl says that it listens on `local`.
pub fn parse_forwarding(line: &str, local: u16) -> bool {
    line.starts_with(&format!("Forwarding from 127.0.0.1:{local} -> "))
}

/// Whether a stderr line of kubectl says that it lost the connection to the Pod.
pub fn says_lost_connection(line: &str) -> bool {
    line.to_lowercase().contains("lost connection")
}

/// Whether a stderr line says that the local port is taken.
fn says_port_busy(line: &str) -> bool {
    line.to_lowercase().contains("address already in use")
}

/// Runs one forward until it is stopped or ends by itself. `on_active` is called once,
/// at the first `Forwarding from 127.0.0.1:<local>` line.
///
/// Every end takes kubectl out of [`kill_all`]'s list and kills its whole process
/// group, then reaps it; when kubectl exited by itself (already reaped), that happens
/// right after the reap, before stderr is drained. Dropping this future kills the
/// group too.
pub async fn run_forward(
    command: ForwardCommand,
    local: u16,
    start_timeout: Duration,
    on_active: impl FnOnce() + Send,
    stop: CancellationToken,
) -> ForwardEnd {
    let mut process = Command::new(&command.program);
    process
        .args(&command.args)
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
    let Ok(mut child) = process.spawn() else {
        return ForwardEnd::Failed {
            code: Code::PortForwardSpawnFailed,
            params: Params::from([(
                param::PATH.to_string(),
                command.program.display().to_string(),
            )]),
            exit_code: None,
            signal: None,
            stderr: Vec::new(),
        };
    };
    let mut group = GroupKill::new(child.id());
    let registered = Registered::new(child.id());
    let mut kept = Kept::default();
    let mut stderr = Lines::new(child.stderr.take());
    let ended = supervise(
        &mut child,
        local,
        start_timeout,
        on_active,
        &stop,
        &mut stderr,
        &mut kept,
    )
    .await;
    // No await since `supervise` returned: when kubectl exited by itself it was reaped
    // just now, and its group is killed before anything else waits (see `GroupKill`).
    drop(registered);
    group.kill_now();
    if matches!(ended, Ended::Exited(_)) {
        // A line written just before the exit ("address already in use"). The kill
        // above closed the pipe of any process kubectl left behind.
        let drain = async {
            while let Some(raw) = stderr.next().await {
                kept.line(&raw);
            }
        };
        let _ = tokio::time::timeout(DRAIN_AFTER_EXIT, drain).await;
    }
    // The leader itself, for systems without process groups (Windows), where the kill
    // above does nothing; on unix it is already dying (and not reaped). Refused for a
    // child already reaped.
    let _ = child.start_kill();
    let _ = child.wait().await;
    let stderr: Vec<String> = kept.lines.into_iter().collect();
    let failed = |code: Code, params: Params, status: Option<ExitStatus>| ForwardEnd::Failed {
        code,
        params,
        exit_code: status.and_then(|status| status.code()),
        signal: status.and_then(signal_of),
        stderr: stderr.clone(),
    };
    match ended {
        Ended::Stopped => ForwardEnd::Stopped,
        Ended::LostConnection => failed(Code::PortForwardLostConnection, Params::new(), None),
        Ended::Timeout => failed(
            Code::PortForwardStartTimeout,
            Params::from([(
                param::SECONDS.to_string(),
                u64::try_from(start_timeout.as_millis())
                    .unwrap_or(u64::MAX)
                    .div_ceil(1000)
                    .to_string(),
            )]),
            None,
        ),
        Ended::Exited(status) if stderr.iter().any(|line| says_port_busy(line)) => failed(
            Code::PortForwardLocalPortBusy,
            Params::from([(param::PORT.to_string(), local.to_string())]),
            status,
        ),
        Ended::Exited(status) => {
            let mut params = Params::new();
            if let Some(code) = status.and_then(|status| status.code()) {
                params.insert(param::EXIT_CODE.to_string(), code.to_string());
            } else if let Some(signal) = status.and_then(signal_of) {
                params.insert(param::SIGNAL.to_string(), signal.to_string());
            }
            failed(Code::PortForwardExited, params, status)
        }
    }
}

/// The signal that ended a process.
#[cfg(unix)]
fn signal_of(status: ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

/// Without signals, an exit code is all there is.
#[cfg(not(unix))]
fn signal_of(_status: ExitStatus) -> Option<i32> {
    None
}

/// How the supervision of a child ended.
enum Ended {
    Stopped,
    LostConnection,
    Timeout,
    Exited(Option<ExitStatus>),
}

/// The last sanitized stderr lines of a forward.
#[derive(Default)]
struct Kept {
    scanner: StderrScanner,
    lines: VecDeque<String>,
}

impl Kept {
    /// Takes one raw stderr line; returns whether it says the connection was lost.
    fn line(&mut self, raw: &[u8]) -> bool {
        let Some(text) = self.scanner.scan(&String::from_utf8_lossy(raw)).text else {
            return false;
        };
        let text: String = text.chars().take(STDERR_LINE_CHARS).collect();
        if text.trim().is_empty() {
            return false;
        }
        let lost = says_lost_connection(&text);
        if self.lines.len() == STDERR_KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back(text);
        lost
    }
}

/// Watches a running child: the stop token, its stdout and `stderr`, its exit, and the
/// start timeout until it listens. Returns as soon as it reaps the child (`Exited`):
/// the caller kills the group, then drains the rest of `stderr`.
async fn supervise<R: AsyncRead + Unpin>(
    child: &mut Child,
    local: u16,
    start_timeout: Duration,
    on_active: impl FnOnce() + Send,
    stop: &CancellationToken,
    stderr: &mut Lines<R>,
    kept: &mut Kept,
) -> Ended {
    let mut stdout = Lines::new(child.stdout.take());
    let mut on_active = Some(on_active);
    let deadline = tokio::time::sleep(start_timeout);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ended::Stopped,
            line = stderr.next(), if !stderr.finished() => {
                if let Some(raw) = line
                    && kept.line(&raw)
                {
                    return Ended::LostConnection;
                }
            }
            line = stdout.next(), if !stdout.finished() => {
                if let Some(raw) = line
                    && on_active.is_some()
                    && parse_forwarding(&String::from_utf8_lossy(&raw), local)
                    && let Some(active) = on_active.take()
                {
                    active();
                }
            }
            status = child.wait() => return Ended::Exited(status.ok()),
            () = &mut deadline, if on_active.is_some() => return Ended::Timeout,
        }
    }
}

/// The lines of a child stream, each cut at [`MAX_LINE_BYTES`]. [`Lines::next`] is
/// cancel-safe: a line is only taken out once it is whole.
struct Lines<R> {
    reader: Option<R>,
    line: Vec<u8>,
    ready: VecDeque<Vec<u8>>,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    fn new(reader: Option<R>) -> Self {
        Lines {
            reader,
            line: Vec::new(),
            ready: VecDeque::new(),
        }
    }

    /// Whether the stream ended and every line was taken.
    fn finished(&self) -> bool {
        self.reader.is_none() && self.ready.is_empty()
    }

    /// The next whole line (without its `\n`); the last one at the end of the stream;
    /// `None` once the stream ended.
    async fn next(&mut self) -> Option<Vec<u8>> {
        loop {
            if let Some(line) = self.ready.pop_front() {
                return Some(line);
            }
            let reader = self.reader.as_mut()?;
            let mut chunk = [0_u8; MAX_LINE_BYTES];
            let read = match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => {
                    self.reader = None;
                    if self.line.is_empty() {
                        return None;
                    }
                    return Some(std::mem::take(&mut self.line));
                }
                Ok(read) => read,
            };
            for &byte in &chunk[..read] {
                if byte == b'\n' {
                    self.ready.push_back(std::mem::take(&mut self.line));
                } else if self.line.len() < MAX_LINE_BYTES {
                    // The rest of a longer line is dropped.
                    self.line.push(byte);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
