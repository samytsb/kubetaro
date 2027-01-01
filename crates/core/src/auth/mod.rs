//! Credential sources.
//!
//! Input: the [`AuthSpec`](crate::live::AuthSpec) of a [`ContextSpec`]. Output: an `Arc<dyn CredentialSource>`
//! (trait in [`crate::live::credentials`]) used by the transport.
//!
//! # Rules
//!
//! - **Static methods.** `token` is returned as is; `tokenFile` and certificate files are
//!   read on each refresh (rotation); unreadable or invalid files give
//!   [`AuthError::CredentialsUnreadable`]. [`crate::live::UnsupportedAuth`] fails at
//!   once with [`AuthError::Unsupported`].
//! - **Exec runner** (own runner, not kube-rs): `tokio::process::Command` started in a
//!   new session with `setsid` (the plugin leads its own group and has no controlling
//!   terminal; the one audited `unsafe` block, in `process.rs`), stdin closed,
//!   stdout read whole (the `ExecCredential`, at most [`MAX_PLUGIN_OUTPUT_BYTES`]; the
//!   run ends with the exit of the plugin: when a process still holds its pipes open,
//!   they are read 1 s more, then only while data is waiting, and what the plugin left
//!   running is not killed),
//!   stderr read line by line and published in [`AuthProgress`] through the stderr
//!   scanner of `sanitize.rs` (the redaction of [`sanitize_stderr_line`], plus PEM
//!   blocks hidden across lines and device codes recognized across lines, kept
//!   readable; never logged). Cancel, timeout and
//!   context switch kill the whole group with `rustix::process::kill_process_group`
//!   (grandchildren included). Timeout 30 s, raised to 5 min as soon as stderr shows a
//!   URL or a device code ([`AuthProgress::Interactive`]). A run that fails publishes
//!   [`AuthProgress::Failed`] with its own last [`STDERR_TAIL_LINES`] lines (none when
//!   the plugin did not start), so the failure banner never needs an earlier update.
//! - **Environment of the plugin**: the [`ResolvedEnv`] (login shell),
//!   plus [`AuthOptions::extra_path`] appended to `PATH`, plus `exec.env`, plus
//!   `KUBERNETES_EXEC_INFO` (with the cluster when `provideClusterInfo`) and
//!   `KUBECONFIG` set to [`ContextSpec::kubeconfig_files`]. Nothing comes from the
//!   environment of the app process. A bare command name is looked up on that PATH; not
//!   found gives [`AuthError::PluginNotFound`].
//! - **`interactiveMode: Always`** gives [`AuthError::PluginNeedsTty`] (the app has no
//!   TTY); `IfAvailable` runs without stdin.
//! - **Approval**: a plugin runs only if [`ApprovalStore::is_approved`] holds
//!   for its [`ApprovalFingerprint`] (absolute resolved program, args, env, kubeconfig
//!   file); otherwise [`AuthError::PluginNotApproved`], and nothing runs at startup. The
//!   UI asks [`exec_approval`] for the fingerprint to approve.
//! - **Refresh**: single flight per source, in a task owned by the source (dropping a
//!   caller never kills a login in progress; the source must be used inside a tokio
//!   runtime); credentials are refreshed at `expirationTimestamp` minus
//!   [`crate::live::credentials::EXPIRY_MARGIN_MS`], but not before half of their
//!   lifetime; after a failure only [`crate::live::credentials::RefreshReason::UserRetry`]
//!   runs the plugin again. A 401 to credentials just obtained after a 401, or the same
//!   token given back, latches [`AuthError::Unauthorized`]. A non-zero exit whose stderr
//!   says the login expired gives [`AuthError::CredentialsExpired`];
//!   [`relogin_command`] gives the command to show then, and [`login_command`] the
//!   login command of a CLI the app knows (aws, gcloud, az), the only one it may open
//!   in a terminal, on a click.
//! - **Login-shell environment** ([`read_login_env`]): `$SHELL -i -l -c '<app>
//!   --print-env <marker>'` with stdin on `/dev/null`, a random marker,
//!   [`crate::live::RESOLVING_ENV_VAR`]`=1` exported, a 3 s timeout, the format of
//!   [`crate::live::env_dump`].
//!
//! # Tests
//!
//! Fake plugins are shell scripts written into a `tempfile::TempDir` at test time
//! (printing a fixed `ExecCredential`, sleeping, printing a device code on stderr,
//! exiting non-zero, spawning a grandchild that must be killed, leaving a process that
//! holds their pipes open after their exit). Never run a real
//! plugin. Tests are `crates/core/tests/processes/auth_*.rs`.
//!
//! [`AuthProgress`]: crate::live::AuthProgress
//! [`AuthProgress::Interactive`]: crate::live::AuthProgress::Interactive
//! [`AuthProgress::Failed`]: crate::live::AuthProgress::Failed

mod approval;
mod exec_credential;
mod exec_source;
mod file_source;
mod login_env;
mod path;
pub(crate) mod process;
mod relogin;
pub(crate) mod sanitize;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::live::{
    AuthError, BearerSource, ContextSpec, CredentialSource, PemSource, ResolvedEnv,
    StaticCredentialSource,
};

pub use self::approval::{
    ApprovalFingerprint, ApprovalStore, ExecApproval, MemoryApprovals, approval_fingerprint,
    exec_approval,
};
pub use self::file_source::read_static_credentials;
pub use self::login_env::{LoginEnvError, LoginEnvRequest, read_login_env};
pub use self::path::{plugin_path_value, resolve_program, search_dirs};
pub use self::relogin::{LoginCommand, login_command, relogin_command};
pub use self::sanitize::sanitize_stderr_line;

/// Timeout of a non-interactive exec plugin.
pub const PLUGIN_TIMEOUT: Duration = Duration::from_secs(30);

/// Timeout once the plugin showed a URL or a device code.
pub const INTERACTIVE_PLUGIN_TIMEOUT: Duration = Duration::from_secs(300);

/// Lines of plugin stderr kept in [`AuthProgress`](crate::live::AuthProgress).
pub const STDERR_TAIL_LINES: usize = 20;

/// The largest `ExecCredential` read from a plugin stdout; more is an invalid output.
pub const MAX_PLUGIN_OUTPUT_BYTES: usize = 1024 * 1024;

/// How to build credential sources.
#[derive(Clone)]
pub struct AuthOptions {
    /// The resolved environment (empty until the login shell was read).
    pub env: ResolvedEnv,
    /// Settings "PATH additionnel", appended to the PATH of plugins.
    pub extra_path: Vec<PathBuf>,
    /// [`PLUGIN_TIMEOUT`] by default.
    pub plugin_timeout: Duration,
    /// [`INTERACTIVE_PLUGIN_TIMEOUT`] by default.
    pub interactive_timeout: Duration,
    /// Where exec approvals are kept (the live host gives a file-backed store).
    pub approvals: Arc<dyn ApprovalStore>,
    /// How the PATH of [`AuthOptions::env`] was read, for example `zsh -il (0.4 s)` or
    /// `zsh -il (timed out after 3 s)`. Copied into [`AuthError::PluginNotFound`] so
    /// that the UI can say which PATH was searched. Not a secret: the
    /// shell name and a duration only.
    pub path_source: Option<String>,
}

impl AuthOptions {
    /// Options with an empty environment, no extra PATH and the default timeouts.
    pub fn new(approvals: Arc<dyn ApprovalStore>) -> Self {
        AuthOptions {
            env: ResolvedEnv::empty(),
            extra_path: Vec::new(),
            plugin_timeout: PLUGIN_TIMEOUT,
            interactive_timeout: INTERACTIVE_PLUGIN_TIMEOUT,
            approvals,
            path_source: None,
        }
    }
}

/// Builds the credential source of `context`.
///
/// Fails at once for an unsupported method (and for an invalid inline certificate);
/// never runs a plugin here (the first [`CredentialSource::current`] does, if
/// approved). File-based credentials are read on the first
/// [`CredentialSource::current`], not here.
pub fn credential_source(
    context: &ContextSpec,
    options: AuthOptions,
) -> Result<Arc<dyn CredentialSource>, AuthError> {
    let auth = &context.auth;
    if let Some(unsupported) = &auth.unsupported {
        return Err(file_source::unsupported_error(unsupported));
    }
    if auth.exec.is_some() {
        let source = exec_source::ExecCredentialSource::new(context, options)?;
        return Ok(Arc::new(source));
    }
    let uses_files = matches!(auth.bearer, Some(BearerSource::File(_)))
        || auth.client_certificate.as_ref().is_some_and(|certificate| {
            matches!(certificate.certificate, PemSource::File(_))
                || matches!(certificate.key, PemSource::File(_))
        });
    if uses_files {
        return Ok(Arc::new(file_source::FileCredentialSource::new(
            auth.clone(),
        )));
    }
    let credentials = read_static_credentials(auth)?;
    Ok(Arc::new(StaticCredentialSource::new(credentials)))
}

/// The wall-clock time in milliseconds since the Unix epoch (expiry checks).
fn now_millis() -> kd_api::UnixMillis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Whole seconds of `duration`, rounded up (a 300 ms timeout is reported as 1 s).
fn whole_seconds(duration: Duration) -> u64 {
    let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    millis.div_ceil(1000)
}

/// Locks a std mutex, keeping the data after a panic in another holder (the state of a
/// credential source stays usable).
fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
