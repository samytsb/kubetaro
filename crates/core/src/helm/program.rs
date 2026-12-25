//! The `helm` of the user, run as a child process: what is asked of it, and how it ended.
//!
//! - The command is an argument list, never a shell line ([`Call`]). A name, a version, a
//!   reference or a path that `helm` could read as an option, or that holds a NUL or a line
//!   break, is refused before anything starts ([`Refused`]).
//! - **The values go by stdin** (`--values=-`) and nowhere else: an argument is seen by every
//!   program of the computer, and a file stays.
//! - The child gets the resolved environment of the login shell only (`env_clear`), its own
//!   session and process group, as `kubectl` does ([`crate::port_forward`]). The variables of
//!   Helm that would lead it to another cluster, account, namespace or storage than the ones
//!   on screen are left out ([`LEFT_OUT`]).
//! - What only reads has a time limit and is killed with its group when nobody waits for it
//!   any more. **What changes a release is never killed**: Helm killed in the middle leaves
//!   the release locked (`pending-upgrade`). It is asked to stop with the signal it handles
//!   ([`Stop`]), and goes on by itself if the app goes away.
//! - What `helm` says is cleaned as the stderr of an exec plugin, and is still a value: it can
//!   quote the ones of the user. It goes to the screen only.
//!
//! Nothing here logs.

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use kd_api::helm_change::HELM_3_MINOR;
use kd_api::secret_values::{RevealedEncoding, RevealedValue};
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::content::MAX_CONTENT_BYTES;
use crate::auth::process::{GroupKill, own_session};
use crate::auth::sanitize::{OpaqueRule, StderrScanner};
use crate::live::ResolvedEnv;

/// The variables of Helm that say another cluster, account, namespace or storage than the
/// ones on screen, or that make it print more. The start of a name.
const LEFT_OUT: [&str; 4] = ["HELM_KUBE", "HELM_NAMESPACE", "HELM_DRIVER", "HELM_DEBUG"];

/// How long the outputs of `helm` are still read once it ended.
const OUTPUT_GRACE: Duration = Duration::from_secs(1);

/// The most lines of what `helm` says kept, and the longest one, in characters.
const SAID_LINES: usize = 40;
const SAID_CHARS: usize = 600;

/// The most bytes of its stderr read.
const MAX_SAID_BYTES: usize = 256 * 1024;

/// A command that cannot go to `helm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused;

/// The version of `helm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct HelmVersion {
    /// `3` in `v3.19.2`.
    pub major: u32,
    /// `19` in `v3.19.2`.
    pub minor: u32,
}

impl HelmVersion {
    /// The version in `text` (`v3.19.2`, `v4.0.0-rc.1+g0123`).
    pub fn of(text: &str) -> Option<HelmVersion> {
        let mut numbers = text.trim().trim_start_matches('v').splitn(3, '.');
        Some(HelmVersion {
            major: numbers.next()?.parse().ok()?,
            minor: numbers.next()?.parse().ok()?,
        })
    }

    /// Whether it simulates an upgrade against the cluster.
    pub fn is_enough(self) -> bool {
        self >= HelmVersion {
            major: 3,
            minor: HELM_3_MINOR,
        }
    }
}

impl std::fmt::Display for HelmVersion {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}", self.major, self.minor)
    }
}

/// The release a command is about, and the context it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The full name of the context.
    pub context: String,
    /// The namespace of the release.
    pub namespace: String,
    /// The name of the release.
    pub release: String,
}

/// Where `helm` gets a chart from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Remote {
    /// `bitnami/redis`, an `oci://` reference, or the URL of a `.tgz`.
    Named(String),
    /// A chart by its name in the repository at `url`.
    In {
        /// The name of the chart.
        chart: String,
        /// The URL of the repository.
        url: String,
    },
}

/// What is asked of `helm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call<'a> {
    /// Its version.
    Version,
    /// The versions of a chart in the repositories it knows. It reads its own files.
    Search {
        /// The name of the chart.
        chart: &'a str,
    },
    /// Read the list of its repositories again, on the network.
    UpdateRepositories,
    /// Copy a chart in `folder`.
    Pull {
        /// Where it is.
        from: &'a Remote,
        /// Its version; empty: the latest one.
        version: &'a str,
        /// The private folder.
        folder: &'a Path,
    },
    /// Make the `.tgz` of a chart that is a folder of this computer, in `folder`.
    Package {
        /// The folder of the chart.
        chart: &'a Path,
        /// The private folder.
        folder: &'a Path,
    },
    /// Simulate an upgrade: the cluster answers, and nothing changes.
    DryRun {
        /// The release.
        place: &'a Place,
        /// The `.tgz` of the chart.
        chart: &'a Path,
    },
    /// Upgrade a release.
    Upgrade {
        /// The release.
        place: &'a Place,
        /// The `.tgz` of the chart.
        chart: &'a Path,
        /// Put the revision before it back if it fails.
        revert: bool,
    },
    /// Roll a release back.
    Rollback {
        /// The release.
        place: &'a Place,
        /// The revision that comes back.
        to: u32,
    },
}

impl Call<'_> {
    /// Its arguments, for a `helm` of `version`.
    pub fn args(&self, version: HelmVersion) -> Result<Vec<OsString>, Refused> {
        let mut args = Vec::new();
        let mut push = |arg: &str| args.push(OsString::from(arg));
        match self {
            Call::Version => {
                push("version");
                push("--template={{.Version}}");
            }
            Call::Search { chart } => {
                for arg in [
                    "search",
                    "repo",
                    safe(chart)?,
                    "--versions",
                    "--output=json",
                ] {
                    push(arg);
                }
            }
            Call::UpdateRepositories => {
                push("repo");
                push("update");
            }
            Call::Pull {
                from,
                version,
                folder,
            } => {
                push("pull");
                match from {
                    Remote::Named(chart) => push(safe(chart)?),
                    Remote::In { chart, url } => {
                        push(safe(chart)?);
                        push(&format!("--repo={}", safe(url)?));
                    }
                }
                if !version.is_empty() {
                    push(&format!("--version={}", safe(version)?));
                }
                args.push(option("--destination=", folder));
            }
            Call::Package { chart, folder } => {
                push("package");
                args.push(safe_path(chart)?);
                args.push(option("--destination=", folder));
            }
            Call::DryRun { place, chart } => {
                args = upgrade(place, chart)?;
                // Written with `=`: `helm` 3 reads the option alone as `client`.
                args.push("--dry-run=server".into());
            }
            Call::Upgrade {
                place,
                chart,
                revert,
            } => {
                args = upgrade(place, chart)?;
                if *revert {
                    args.push(if version.major >= 4 {
                        "--rollback-on-failure".into()
                    } else {
                        "--atomic".into()
                    });
                }
            }
            Call::Rollback { place, to } => {
                // `0` is the revision before, for `helm`: never what the screen said.
                if *to == 0 {
                    return Err(Refused);
                }
                push("rollback");
                push(safe(&place.release)?);
                push(&to.to_string());
                args.extend(place.options()?);
            }
        }
        Ok(args)
    }
}

/// The arguments the simulation of an upgrade and the upgrade share: what is confirmed is
/// what was simulated.
fn upgrade(place: &Place, chart: &Path) -> Result<Vec<OsString>, Refused> {
    let mut args = vec![
        OsString::from("upgrade"),
        OsString::from(safe(&place.release)?),
        safe_path(chart)?,
    ];
    args.extend(place.options()?);
    args.extend(["--reset-values", "--values=-", "--output=json"].map(OsString::from));
    Ok(args)
}

impl Place {
    fn options(&self) -> Result<[OsString; 2], Refused> {
        Ok([
            format!("--kube-context={}", safe(&self.context)?).into(),
            format!("--namespace={}", safe(&self.namespace)?).into(),
        ])
    }
}

/// `value`, unless `helm` could read it as an option or as more than one line.
fn safe(value: &str) -> Result<&str, Refused> {
    let refused = value.is_empty() || value.starts_with('-') || value.contains(['\0', '\n', '\r']);
    if refused { Err(Refused) } else { Ok(value) }
}

/// A path, whole: one that is not could be read as an option, or as a chart of a repository.
fn safe_path(path: &Path) -> Result<OsString, Refused> {
    if path.is_absolute() {
        Ok(path.as_os_str().to_os_string())
    } else {
        Err(Refused)
    }
}

fn option(name: &str, value: &Path) -> OsString {
    let mut text = OsString::from(name);
    text.push(value);
    text
}

/// The `helm` found on this computer, and the environment it gets.
#[derive(Clone)]
pub struct Helm {
    program: PathBuf,
    env: Arc<Vec<(OsString, SecretString)>>,
}

impl Helm {
    /// `program` with every variable of `env` but those of [`LEFT_OUT`], with `path` as
    /// `PATH` and `kubeconfig` as `KUBECONFIG` (each removed when `None`).
    pub fn new(
        program: PathBuf,
        env: &ResolvedEnv,
        path: Option<OsString>,
        kubeconfig: Option<OsString>,
    ) -> Helm {
        let mut vars: Vec<(OsString, SecretString)> = env
            .iter_exposed()
            .filter(|(name, _)| *name != "PATH" && *name != "KUBECONFIG")
            .filter(|(name, _)| !LEFT_OUT.iter().any(|start| name.starts_with(start)))
            .map(|(name, value)| (OsString::from(name), SecretString::from(value)))
            .collect();
        for (name, value) in [("PATH", path), ("KUBECONFIG", kubeconfig)] {
            if let Some(value) = value {
                let value = SecretString::from(value.to_string_lossy().into_owned());
                vars.push((OsString::from(name), value));
            }
        }
        Helm {
            program,
            env: Arc::new(vars),
        }
    }

    fn command(&self, args: &[OsString]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .env_clear()
            .envs(
                self.env
                    .iter()
                    .map(|(name, value)| (name.as_os_str(), OsStr::new(value.expose_secret()))),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_session(&mut command);
        command
    }

    /// Runs what only reads, for at most `most`. Dropped, it kills `helm` and what it
    /// started.
    pub async fn read(
        &self,
        args: &[OsString],
        input: Option<&SecretString>,
        most: Duration,
    ) -> HelmEnd {
        let mut command = self.command(args);
        command.kill_on_drop(true);
        let Ok(mut child) = spawn(&mut command, input) else {
            return HelmEnd::NotStarted;
        };
        // Killed when it is late or dropped, and as soon as `helm` ended: a process it left
        // behind changes nothing.
        let mut group = GroupKill::new(child.id());
        let never = Stop::default();
        let run = follow(&mut child, input, &never, || group.kill_now());
        tokio::time::timeout(most, run)
            .await
            .unwrap_or(HelmEnd::TimedOut)
    }

    /// Runs what changes a release, to its end. `helm` is never killed: dropped, this only
    /// stops listening to it.
    pub async fn change(
        &self,
        args: &[OsString],
        input: Option<&SecretString>,
        stop: &Stop,
    ) -> HelmEnd {
        match spawn(&mut self.command(args), input) {
            Ok(mut child) => follow(&mut child, input, stop, || {}).await,
            Err(_) => HelmEnd::NotStarted,
        }
    }
}

impl std::fmt::Debug for Helm {
    /// The program only: the environment holds secrets.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Helm")
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

/// Asks a change that runs to stop, once: `helm` gets the signal it handles, and ends when it
/// has written what became of the release.
#[derive(Debug, Clone, Default)]
pub struct Stop(CancellationToken);

impl Stop {
    /// Asks.
    pub fn ask(&self) {
        self.0.cancel();
    }

    /// Whether it was asked.
    pub fn is_asked(&self) -> bool {
        self.0.is_cancelled()
    }
}

/// How `helm` ended.
#[derive(Debug)]
pub enum HelmEnd {
    /// It ended by itself.
    Ended {
        /// It says that all went well.
        ok: bool,
        /// Its stdout; `None`: more than a release can hold.
        output: Option<Output>,
        /// What it said on stderr, cleaned.
        said: Option<RevealedValue>,
    },
    /// It could not start.
    NotStarted,
    /// It did not end in time.
    TimedOut,
}

/// The stdout of `helm`: a release, with its values. Wiped when dropped.
pub struct Output(Zeroizing<Vec<u8>>);

impl Output {
    /// Its bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for Output {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Output({} bytes)", self.0.len())
    }
}

fn spawn(
    command: &mut Command,
    input: Option<&SecretString>,
) -> std::io::Result<tokio::process::Child> {
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    command.spawn()
}

/// Gives `helm` its input, reads what it writes, passes the stop on, and waits for its end.
/// `reaped` is called right after it, with no await in between (see [`GroupKill`]).
async fn follow(
    child: &mut tokio::process::Child,
    input: Option<&SecretString>,
    stop: &Stop,
    reaped: impl FnOnce(),
) -> HelmEnd {
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let leader = child.id();
    // Done a moment after `helm` ended: a process it left may hold its outputs open.
    let late = CancellationToken::new();
    let wait = async {
        let mut asked = false;
        let status = loop {
            tokio::select! {
                status = child.wait() => break status.ok(),
                () = stop.0.cancelled(), if !asked => {
                    asked = true;
                    ask_to_end(leader);
                }
            }
        };
        reaped();
        let late = late.clone();
        tokio::spawn(async move {
            tokio::time::sleep(OUTPUT_GRACE).await;
            late.cancel();
        });
        status
    };
    let (status, (), output, said) = tokio::join!(
        wait,
        give(stdin, input),
        drain(stdout, MAX_CONTENT_BYTES, late.cancelled()),
        drain(stderr, MAX_SAID_BYTES, late.cancelled()),
    );
    HelmEnd::Ended {
        ok: status.as_ref().is_some_and(ExitStatus::success),
        output: (!output.cut).then_some(Output(output.bytes)),
        said: said_of(&said.bytes),
    }
}

/// Writes the values, then closes: `helm` reads its stdin to the end.
async fn give(stdin: Option<ChildStdin>, input: Option<&SecretString>) {
    if let (Some(mut stdin), Some(input)) = (stdin, input) {
        // `helm` may end before it read them (a chart that is not there): it says why.
        let _ = stdin.write_all(input.expose_secret().as_bytes()).await;
        let _ = stdin.shutdown().await;
    }
}

/// What was read of an output.
struct Drained {
    bytes: Zeroizing<Vec<u8>>,
    /// There was more.
    cut: bool,
}

/// Reads `reader` to its end, or until `late` when nothing more waits in it. It keeps `most`
/// bytes and goes on: a full pipe would hold `helm` in the middle of a change.
async fn drain(
    reader: Option<impl AsyncRead + Unpin>,
    most: usize,
    late: impl Future<Output = ()>,
) -> Drained {
    let mut drained = Drained {
        bytes: Zeroizing::new(Vec::new()),
        cut: false,
    };
    let Some(mut reader) = reader else {
        return drained;
    };
    let mut late = pin!(late);
    let mut chunk = Zeroizing::new([0_u8; 8192]);
    loop {
        let read = tokio::select! {
            biased;
            read = reader.read(&mut chunk[..]) => read.unwrap_or(0),
            () = &mut late => 0,
        };
        if read == 0 {
            return drained;
        }
        let kept = read.min(most.saturating_sub(drained.bytes.len()));
        drained.cut |= kept < read;
        append(&mut drained.bytes, &chunk[..kept]);
    }
}

/// Adds `more` to `bytes`, wiping the buffer it leaves when it grows.
fn append(bytes: &mut Zeroizing<Vec<u8>>, more: &[u8]) {
    let needed = bytes.len() + more.len();
    if needed > bytes.capacity() {
        let mut larger = Zeroizing::new(Vec::with_capacity(needed.next_power_of_two()));
        larger.extend_from_slice(bytes);
        *bytes = larger;
    }
    bytes.extend_from_slice(more);
}

/// Sends `helm` the signal it handles. To it alone: a plugin that renews an account in its
/// group ends its work.
#[cfg(unix)]
fn ask_to_end(leader: Option<u32>) {
    use rustix::process::{Pid, Signal, kill_process};
    let pid = leader
        .and_then(|leader| i32::try_from(leader).ok())
        .and_then(Pid::from_raw);
    if let Some(pid) = pid {
        // The caller has not reaped it: the number is still its own.
        let _ = kill_process(pid, Signal::TERM);
    }
}

/// Windows has no such signal: `helm` goes on ([`kd_api::helm_change::ReleaseOperation::can_stop`]).
#[cfg(not(unix))]
fn ask_to_end(_leader: Option<u32>) {}

/// What `helm` said, for the screen: from its `Error:` when there is one, cleaned, without
/// what looks like a token. At most [`SAID_LINES`] lines: the last ones when it gives no error.
fn said_of(stderr: &[u8]) -> Option<RevealedValue> {
    let text = Zeroizing::new(String::from_utf8_lossy(stderr).into_owned());
    let mut scanner = StderrScanner::with_rule(OpaqueRule::Segments);
    let lines: Vec<String> = text
        .lines()
        .filter_map(|line| scanner.redact_line(line))
        .map(|line| line.chars().take(SAID_CHARS).collect::<String>())
        .filter(|line| !line.trim().is_empty())
        .collect();
    let first = lines
        .iter()
        .position(|line| line.starts_with("Error:"))
        .unwrap_or(lines.len().saturating_sub(SAID_LINES));
    let last = lines.len().min(first + SAID_LINES);
    let said = lines[first..last].join("\n");
    (!said.is_empty()).then(|| RevealedValue::new(RevealedEncoding::Text, SecretString::from(said)))
}
