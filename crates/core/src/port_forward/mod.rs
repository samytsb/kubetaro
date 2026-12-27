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
//!   and its last [`STDERR_KEPT`] lines are kept for the failed state.
//! - One run never reconnects: it ends, and says why ([`ForwardEnd`]). The host runs
//!   another one (rule L8). kubectl can outlive what it forwards to; two kinds of lines
//!   say so, both on a connection the user makes, and end the run as a lost connection
//!   does: the Pod behind it is gone (`an error occurred forwarding …: … not found`, a
//!   sandbox or a container; kubectl before 1.23 goes on after it), and no stream can be
//!   opened any more (`error creating error stream …: Timeout occurred`, after a sleep or
//!   a lost network; kubectl goes on after it).
//! - Before any connection a dead Pod shows nowhere in kubectl: [`ForwardPods`] tells it
//!   from the Pods the app watches.
//!
//! Nothing here logs: the host logs one line per start, stop and failure, never an
//! environment value, the argument list or stderr.

mod pods;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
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
use crate::edit::refused_by_a_rule;
use crate::live::ResolvedEnv;

pub use pods::ForwardPods;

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
    /// Its stop token was cancelled, or the app quits ([`kill_all`], [`close`]).
    Stopped,
    /// It ended by itself, never listened, or could not start.
    Failed {
        /// `port_forward.spawn_failed`, `.start_timeout`, what kubectl said (`Sign`),
        /// or `.exited` when it said nothing known.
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

/// The forwards that run in this process.
struct Group {
    /// Their pids (the leaders of their groups).
    pids: Vec<u32>,
    /// The app quits: a forward that starts now is killed at once ([`close`]).
    closed: bool,
}

static RUNNING: Mutex<Group> = Mutex::new(Group {
    pids: Vec::new(),
    closed: false,
});

fn running() -> MutexGuard<'static, Group> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the pid of a running forward in [`RUNNING`] until dropped.
struct Registered {
    pid: Option<u32>,
}

impl Registered {
    /// `None` once the app quits: the caller kills what it just started.
    fn new(pid: Option<u32>) -> Option<Self> {
        let mut group = running();
        if group.closed {
            return None;
        }
        group.pids.extend(pid);
        Some(Registered { pid })
    }

    /// Whether [`kill_all`] ended this forward.
    fn killed(&self) -> bool {
        self.pid.is_some_and(|pid| !running().pids.contains(&pid))
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        if let Some(pid) = self.pid.take() {
            running().pids.retain(|known| *known != pid);
        }
    }
}

/// Kills the process group (on Windows, the process tree) of every forward of this process;
/// returns how many there were. Their futures then end as stopped.
pub fn kill_all() -> usize {
    let pids = std::mem::take(&mut running().pids);
    for pid in &pids {
        GroupKill::new(Some(*pid)).kill_now();
    }
    pids.len()
}

/// [`kill_all`] for good (quit, relaunch after a panic): no forward of this process runs
/// any more, not even a reconnection that was about to start.
pub fn close() -> usize {
    running().closed = true;
    kill_all()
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

/// What a stderr line of kubectl says about a forward. The order is the one of the
/// reasons: of all that the last lines say, the first one of this list is the reason of
/// the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sign {
    /// The local port is taken.
    PortBusy,
    /// The credentials were refused, or their plugin failed.
    SignIn,
    /// A 403: a right is missing.
    Forbidden,
    /// A 403 that names no right: a policy or a quota of the cluster.
    Denied,
    /// The object does not exist, or it is a Pod that ended.
    TargetGone,
    /// Nothing listens on the port in the Pod.
    Refused,
    /// The Pod kubectl picked is gone.
    PodGone,
    /// The Pod kubectl picked does not run yet.
    PodNotReady,
    /// The connection to the Pod is lost.
    Lost,
    /// The API server, or the node of the Pod, does not answer.
    Unreachable,
}

impl Sign {
    /// What `line` says about a forward to `target`, if anything.
    pub fn of(line: &str, target: &ForwardTarget) -> Option<Sign> {
        let by_a_rule = refused_by_a_rule(line);
        let line = line.to_lowercase();
        let says = |words: &[&str]| words.iter().any(|word| line.contains(word));
        if says(&[
            "lost connection",
            "error creating error stream",
            "error creating forwarding stream",
        ]) {
            return Some(Sign::Lost);
        }
        if says(&[
            "address already in use",
            "only one usage of each socket address",
        ]) {
            return Some(Sign::PortBusy);
        }
        // What the node answers on one connection of the user.
        if says(&["an error occurred forwarding"]) {
            if says(&["connection refused"]) {
                return Some(Sign::Refused);
            }
            let gone = says(&[
                "not found",
                "no such container",
                "no such file or directory",
                "is closed",
                "not running",
                "does not exist",
            ]);
            // `socat not found`: a tool the node lacks, not the Pod.
            return (gone && !says(&["socat"])).then_some(Sign::PodGone);
        }
        if says(&["must be logged in", "unauthorized", "getting credentials"]) {
            return Some(Sign::SignIn);
        }
        if says(&["forbidden"]) {
            return Some(if by_a_rule {
                Sign::Denied
            } else {
                Sign::Forbidden
            });
        }
        if says(&["pod is not running"]) {
            let ended = says(&["status=succeeded", "status=failed"]);
            return Some(if ended && target.kind == ForwardKind::Pod {
                Sign::TargetGone
            } else {
                Sign::PodNotReady
            });
        }
        if line.contains(&format!("\"{}\" not found", target.name.to_lowercase())) {
            return Some(Sign::TargetGone);
        }
        if says(&["(notfound)", "pod does not exist", "pod not found"]) {
            return Some(Sign::PodGone);
        }
        says(&[
            "unable to connect to the server",
            "the connection to the server",
            "error dialing backend",
            "i/o timeout",
            "no such host",
            "connection refused",
            "network is unreachable",
            "no route to host",
        ])
        .then_some(Sign::Unreachable)
    }

    /// Whether kubectl forwards nothing any more after it, even when it goes on.
    fn ends(self) -> bool {
        matches!(self, Sign::Lost | Sign::PodGone)
    }

    /// The reason to show, with its parameters.
    fn reason(self, target: &ForwardTarget) -> (Code, Params) {
        let object = || {
            Params::from([
                (param::KIND.to_string(), target.kind.name().to_string()),
                (param::NAME.to_string(), target.name.clone()),
            ])
        };
        match self {
            Sign::PortBusy => (
                Code::PortForwardLocalPortBusy,
                Params::from([(param::PORT.to_string(), target.local.to_string())]),
            ),
            Sign::SignIn => (Code::PortForwardSignIn, Params::new()),
            Sign::Forbidden => (Code::PortForwardForbidden, Params::new()),
            Sign::Denied => (Code::PortForwardDenied, Params::new()),
            Sign::TargetGone => (Code::PortForwardTargetGone, object()),
            Sign::Refused => (Code::PortForwardRefused, Params::new()),
            Sign::PodGone => (Code::PortForwardPodGone, Params::new()),
            Sign::PodNotReady => (
                Code::PortForwardPodNotReady,
                if target.kind == ForwardKind::Pod {
                    Params::new()
                } else {
                    object()
                },
            ),
            Sign::Lost => (Code::PortForwardLostConnection, Params::new()),
            Sign::Unreachable => (Code::PortForwardUnreachable, Params::new()),
        }
    }
}

/// Runs one forward to `target` until it is stopped or ends by itself. `on_active` is
/// called once, at the first `Forwarding from 127.0.0.1:<local>` line.
///
/// Every end takes kubectl out of [`kill_all`]'s list and kills its whole process
/// group, then reaps it; when kubectl exited by itself (already reaped), that happens
/// right after the reap, before stderr is drained. Dropping this future kills the
/// group too.
pub async fn run_forward(
    command: ForwardCommand,
    target: ForwardTarget,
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
    let Some(registered) = Registered::new(child.id()) else {
        group.kill_now();
        let _ = child.wait().await;
        return ForwardEnd::Stopped;
    };
    let mut kept = Kept::new(&target);
    let mut stderr = Lines::new(child.stderr.take());
    let ended = supervise(
        &mut child,
        target.local,
        start_timeout,
        on_active,
        &stop,
        &mut stderr,
        &mut kept,
    )
    .await;
    // No await since `supervise` returned: when kubectl exited by itself it was reaped
    // just now, and its group is killed before anything else waits (see `GroupKill`).
    let quits = registered.killed();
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
    // The leader itself, should the kill above have failed (`taskkill` on Windows); it is
    // otherwise already dying (and not reaped). Refused for a child already reaped.
    let _ = child.start_kill();
    let _ = child.wait().await;
    if quits {
        return ForwardEnd::Stopped;
    }
    let said = kept.reason();
    let stderr: Vec<String> = kept.lines.into_iter().map(|(line, _)| line).collect();
    let failed = |code: Code, params: Params, status: Option<ExitStatus>| ForwardEnd::Failed {
        code,
        params,
        exit_code: status.and_then(|status| status.code()),
        signal: status.and_then(signal_of),
        stderr: stderr.clone(),
    };
    match ended {
        Ended::Stopped => ForwardEnd::Stopped,
        Ended::Lost => {
            let (code, params) = said.unwrap_or_else(|| Sign::Lost.reason(&target));
            failed(code, params, None)
        }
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
        Ended::Exited(status) => {
            if let Some((code, params)) = said {
                return failed(code, params, status);
            }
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
    Lost,
    Timeout,
    Exited(Option<ExitStatus>),
}

/// The last sanitized stderr lines of a forward, each with what it says.
struct Kept<'a> {
    target: &'a ForwardTarget,
    scanner: StderrScanner,
    lines: VecDeque<(String, Option<Sign>)>,
}

impl<'a> Kept<'a> {
    fn new(target: &'a ForwardTarget) -> Self {
        Kept {
            target,
            scanner: StderrScanner::default(),
            lines: VecDeque::new(),
        }
    }

    /// Takes one raw stderr line; returns whether kubectl forwards nothing any more.
    fn line(&mut self, raw: &[u8]) -> bool {
        let raw = String::from_utf8_lossy(raw);
        let Some(text) = self.scanner.scan(&raw).text else {
            return false;
        };
        let text: String = text.chars().take(STDERR_LINE_CHARS).collect();
        if text.trim().is_empty() {
            return false;
        }
        // Read from the raw line: a long name is redacted in the kept one.
        let sign = Sign::of(&raw, self.target);
        if self.lines.len() == STDERR_KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back((text, sign));
        sign.is_some_and(Sign::ends)
    }

    /// The reason the kept lines give, if any.
    fn reason(&self) -> Option<(Code, Params)> {
        let sign = self.lines.iter().filter_map(|(_, sign)| *sign).min()?;
        Some(sign.reason(self.target))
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
    kept: &mut Kept<'_>,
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
                    return Ended::Lost;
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
