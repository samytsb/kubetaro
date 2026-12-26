//! The credential source of an exec plugin.
//!
//! # Single flight owned by the source
//!
//! A run of the plugin is a tokio task owned by the source, not a part of the future of
//! the caller that started it. Callers only wait for its result, so dropping a caller (a
//! request deadline, a view change) never kills a login the user is in the middle of,
//! and the callers queued behind it never start a second run. The run ends with its own
//! result, with [`CredentialSource::cancel`] (latched as
//! [`AuthError::PluginCancelled`]), or when the source is dropped (the task is aborted,
//! which kills the process group).
//!
//! # Latching
//!
//! A failure is kept and given back without running the plugin again until
//! [`RefreshReason::UserRetry`], so that a plugin that opened a browser is never
//! relaunched by itself. A server that keeps refusing fresh credentials with 401 is
//! latched as [`AuthError::Unauthorized`] too (see [`unauthorized_step`]).

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kd_api::UnixMillis;
use secrecy::SecretString;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::live::credentials::EXPIRY_MARGIN_MS;
use crate::live::{
    AuthError, AuthProgress, BoxFuture, ClusterTarget, ContextSpec, CredentialSource, Credentials,
    ExecInteractiveMode, ExecSpec, HasCode, RefreshReason,
};

use super::approval::approval_fingerprint;
use super::exec_credential::{SUPPORTED_API_VERSIONS, exec_info_json, parse_exec_credential};
use super::file_source::same_secrets;
use super::process::{PluginCommand, Reporter, Timeouts, run_plugin, wipe};
use super::{AuthOptions, lock, now_millis, path};

/// How long after an [`RefreshReason::Unauthorized`] refresh another 401 is taken for a
/// late answer to a request sent with older credentials (the header timeout of the
/// transport): the new credentials are returned without running the plugin. After that
/// window, a 401 means the server refuses the new credentials too, and it is latched.
const UNAUTHORIZED_GRACE_MS: i64 = 30_000;

/// The result a run publishes to the callers waiting for it (`None` until it ends).
type RunResult = Option<Result<Credentials, AuthError>>;

/// Credentials obtained by running an approved exec plugin.
pub(super) struct ExecCredentialSource {
    runner: Arc<Runner>,
    state: Arc<Mutex<ExecState>>,
}

/// What a run needs: the plugin, its context and where to publish progress.
struct Runner {
    spec: ExecSpec,
    plugin: String,
    target: ClusterTarget,
    user_file: PathBuf,
    kubeconfig_files: Vec<PathBuf>,
    options: AuthOptions,
    progress: watch::Sender<AuthProgress>,
}

/// What the source remembers between runs.
#[derive(Default)]
struct ExecState {
    cached: Option<Cached>,
    failure: Option<AuthError>,
    /// Serial of the last credentials obtained.
    serial: u64,
    /// The run going on, if any.
    flight: Option<Flight>,
    /// Identifier of the next run.
    next_flight: u64,
}

/// Credentials kept between calls, with when and why they were obtained.
struct Cached {
    credentials: Credentials,
    /// Wall-clock time at which the plugin gave them.
    obtained_at: UnixMillis,
    /// Whether they came from a refresh after a 401.
    after_unauthorized: bool,
}

/// One run of the plugin.
struct Flight {
    id: u64,
    /// Where the run publishes its result.
    result: watch::Receiver<RunResult>,
    /// Stops the run with [`AuthError::PluginCancelled`].
    cancel: CancellationToken,
    /// The task of the run; aborted when the flight is dropped.
    task: AbortOnDrop,
}

/// Why a run was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunKind {
    /// No usable credentials, or they expire soon.
    Obtain,
    /// The server answered 401 to the credentials in `rejected`.
    Unauthorized,
}

/// What to do with a [`RefreshReason::Unauthorized`] when no run is going on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnauthorizedStep {
    /// Run the plugin again.
    Run,
    /// Give back the cached credentials (a late 401 for older credentials).
    UseCache,
    /// The server refuses credentials just obtained after a 401: latch.
    Latch,
}

/// A task handle that aborts the task when dropped, unless detached.
struct AbortOnDrop(Option<JoinHandle<()>>);

impl AbortOnDrop {
    /// Lets the task finish on its own (it is the one calling this).
    fn detach(mut self) {
        self.0.take();
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

impl ExecCredentialSource {
    /// A source for the exec plugin of `context`. Runs nothing.
    pub(super) fn new(context: &ContextSpec, options: AuthOptions) -> Result<Self, AuthError> {
        let spec = context.auth.exec.clone().ok_or(AuthError::Unsupported {
            name: String::from("exec"),
        })?;
        let (progress, _) = watch::channel(AuthProgress::Idle);
        let runner = Runner {
            plugin: spec.plugin_name(),
            spec,
            target: context.target.clone(),
            user_file: context.user_file.clone(),
            kubeconfig_files: context.kubeconfig_files.clone(),
            options,
            progress,
        };
        Ok(ExecCredentialSource {
            runner: Arc::new(runner),
            state: Arc::new(Mutex::new(ExecState::default())),
        })
    }

    /// Joins the run going on, or starts one of `kind`. Called with the state locked.
    fn join_or_start(
        &self,
        state: &mut ExecState,
        kind: RunKind,
    ) -> (u64, watch::Receiver<RunResult>) {
        if let Some(flight) = &state.flight {
            return (flight.id, flight.result.clone());
        }
        let rejected = match kind {
            RunKind::Unauthorized => state
                .cached
                .as_ref()
                .map(|cached| cached.credentials.clone()),
            RunKind::Obtain => None,
        };
        state.cached = None;
        let id = state.next_flight;
        state.next_flight += 1;
        let (sender, receiver) = watch::channel(None);
        let cancel = CancellationToken::new();
        let task = tokio::spawn(run_flight(
            Arc::clone(&self.runner),
            Arc::clone(&self.state),
            id,
            kind,
            rejected,
            cancel.clone(),
            sender,
        ));
        state.flight = Some(Flight {
            id,
            result: receiver.clone(),
            cancel,
            task: AbortOnDrop(Some(task)),
        });
        (id, receiver)
    }

    /// Waits for the result of the run `id`.
    async fn wait(
        &self,
        id: u64,
        mut result: watch::Receiver<RunResult>,
    ) -> Result<Credentials, AuthError> {
        let outcome = match result.wait_for(Option::is_some).await {
            Ok(value) => value.clone(),
            Err(_) => None,
        };
        match outcome {
            Some(outcome) => outcome,
            None => self.run_lost(id),
        }
    }

    /// The task of run `id` ended without a result (it panicked): latch a cancel, so
    /// that the callers queued behind it do not start the plugin again.
    fn run_lost(&self, id: u64) -> Result<Credentials, AuthError> {
        let error = AuthError::PluginCancelled {
            plugin: self.runner.plugin.clone(),
        };
        let mut state = lock(&self.state);
        if state.flight.as_ref().is_some_and(|flight| flight.id == id) {
            state.flight = None;
            state.cached = None;
            state.failure = Some(error.clone());
            // The stderr of the lost run went with its task.
            self.runner.publish_failure(&error, Vec::new());
        }
        Err(error)
    }
}

impl CredentialSource for ExecCredentialSource {
    fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        Box::pin(async move {
            let (id, result) = {
                let mut state = lock(&self.state);
                if let Some(failure) = &state.failure {
                    return Err(failure.clone());
                }
                if let Some(cached) = fresh_cache(&state, now_millis()) {
                    return Ok(cached);
                }
                self.join_or_start(&mut state, RunKind::Obtain)
            };
            self.wait(id, result).await
        })
    }

    fn refresh(&self, reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        Box::pin(async move {
            let (id, result) = {
                let mut state = lock(&self.state);
                if reason == RefreshReason::UserRetry {
                    state.failure = None;
                }
                if let Some(failure) = &state.failure {
                    return Err(failure.clone());
                }
                let kind = match reason {
                    RefreshReason::Unauthorized => RunKind::Unauthorized,
                    RefreshReason::Expiring | RefreshReason::UserRetry => RunKind::Obtain,
                };
                if kind == RunKind::Unauthorized && state.flight.is_none() {
                    match unauthorized_step(&state, now_millis()) {
                        UnauthorizedStep::Run => {}
                        UnauthorizedStep::UseCache => {
                            if let Some(cached) = fresh_cache(&state, now_millis()) {
                                return Ok(cached);
                            }
                        }
                        UnauthorizedStep::Latch => {
                            let error = AuthError::Unauthorized;
                            state.cached = None;
                            state.failure = Some(error.clone());
                            // No run: the stderr of the run that gave these credentials
                            // is not the cause.
                            self.runner.publish_failure(&error, Vec::new());
                            tracing::warn!(
                                plugin = %self.runner.plugin,
                                "server refuses the credentials of the exec plugin"
                            );
                            return Err(error);
                        }
                    }
                }
                // A run going on is the refresh: its result is newer than any cache.
                self.join_or_start(&mut state, kind)
            };
            self.wait(id, result).await
        })
    }

    fn cancel(&self) {
        if let Some(flight) = &lock(&self.state).flight {
            flight.cancel.cancel();
        }
    }

    fn progress(&self) -> watch::Receiver<AuthProgress> {
        self.runner.progress.subscribe()
    }
}

impl Drop for ExecCredentialSource {
    fn drop(&mut self) {
        // Aborting the task drops the run, which kills the process group of the plugin.
        let flight = lock(&self.state).flight.take();
        drop(flight);
    }
}

/// The task of one run: runs the plugin, records the result in the state, then
/// publishes it to the waiting callers.
async fn run_flight(
    runner: Arc<Runner>,
    state: Arc<Mutex<ExecState>>,
    id: u64,
    kind: RunKind,
    rejected: Option<Credentials>,
    cancel: CancellationToken,
    result_sender: watch::Sender<RunResult>,
) {
    let started = tokio::time::Instant::now();
    let Run {
        mut result,
        stderr_tail,
    } = runner.run_once(&cancel).await;
    let obtained_at = now_millis();
    if kind == RunKind::Unauthorized
        && let (Ok(credentials), Some(rejected)) = (&result, &rejected)
        && same_secrets(credentials, rejected)
    {
        // The plugin gave back the token the server just refused.
        result = Err(AuthError::Unauthorized);
    }
    let mut guard = lock(&state);
    let result = match result {
        Ok(mut credentials) => {
            guard.serial += 1;
            credentials.serial = guard.serial;
            guard.cached = Some(Cached {
                credentials: credentials.clone(),
                obtained_at,
                after_unauthorized: kind == RunKind::Unauthorized,
            });
            guard.failure = None;
            runner.progress.send_replace(AuthProgress::Idle);
            tracing::info!(
                plugin = %runner.plugin,
                elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "exec plugin gave credentials"
            );
            Ok(credentials)
        }
        Err(error) => {
            guard.cached = None;
            guard.failure = Some(error.clone());
            runner.publish_failure(&error, stderr_tail);
            tracing::warn!(plugin = %runner.plugin, code = %error.code(), "exec plugin failed");
            Err(error)
        }
    };
    let finished = guard.flight.take_if(|flight| flight.id == id);
    result_sender.send_replace(Some(result));
    drop(guard);
    if let Some(flight) = finished {
        // This task is the one ending: let it finish instead of aborting itself.
        flight.task.detach();
    }
}

/// How one run of the plugin ended: its result and the stderr it left.
struct Run {
    result: Result<Credentials, AuthError>,
    /// The last sanitized stderr lines of this run; empty when the plugin did not start
    /// (needs a terminal, unsupported version, not found, not approved).
    stderr_tail: Vec<String>,
}

impl Runner {
    /// Publishes `Failed` for `error`, with the stderr tail of the run that failed
    /// (empty when no plugin ran for it), so that the failure banner never depends on
    /// having seen the `Connecting` state before.
    fn publish_failure(&self, error: &AuthError, stderr_tail: Vec<String>) {
        self.progress.send_replace(AuthProgress::Failed {
            code: error.code(),
            params: error.params(),
            stderr_tail,
        });
    }

    /// The error for a plugin missing from the PATH.
    fn not_found(&self) -> AuthError {
        AuthError::PluginNotFound {
            plugin: self.plugin.clone(),
            path_source: self.options.path_source.clone(),
        }
    }

    /// Checks, resolves and runs the plugin once.
    async fn run_once(&self, cancel: &CancellationToken) -> Run {
        let command = match self.command() {
            Ok(command) => command,
            Err(error) => {
                return Run {
                    result: Err(error),
                    stderr_tail: Vec::new(),
                };
            }
        };
        let plugin = self.plugin.as_str();
        let timeouts = Timeouts {
            normal: self.options.plugin_timeout,
            interactive: self.options.interactive_timeout,
        };
        tracing::info!(plugin = %plugin, "exec plugin started");
        let mut reporter = Reporter::start(&self.progress, plugin, now_millis());
        let run = run_plugin(&command, plugin, timeouts, &mut reporter, cancel).await;
        let result = match run {
            Ok(mut stdout) => {
                let parsed = parse_exec_credential(&stdout, &self.spec, plugin, now_millis());
                wipe(&mut stdout);
                parsed
            }
            Err(AuthError::PluginNotFound { .. }) => Err(self.not_found()),
            // An expired SSO session makes real plugins exit non-zero: say so, so that
            // the UI shows the login command to run again.
            Err(AuthError::PluginFailed { .. }) if reporter.saw_expiry() => {
                Err(AuthError::CredentialsExpired {
                    plugin: Some(plugin.to_string()),
                })
            }
            Err(error) => Err(error),
        };
        Run {
            result,
            stderr_tail: reporter.stderr_tail(),
        }
    }

    /// Checks and resolves the plugin: what to run, once approved.
    fn command(&self) -> Result<PluginCommand, AuthError> {
        let plugin = self.plugin.as_str();
        if self.spec.interactive_mode == ExecInteractiveMode::Always {
            return Err(AuthError::PluginNeedsTty {
                plugin: plugin.to_string(),
            });
        }
        if !SUPPORTED_API_VERSIONS.contains(&self.spec.api_version.as_str()) {
            return Err(AuthError::PluginInvalidOutput {
                plugin: plugin.to_string(),
            });
        }
        let program = path::resolve_program(
            &self.spec.command,
            &self.options.env,
            &self.options.extra_path,
        )
        .ok_or_else(|| self.not_found())?;
        let fingerprint = approval_fingerprint(&self.spec, &program, &self.user_file);
        if !self.options.approvals.is_approved(&fingerprint) {
            return Err(AuthError::PluginNotApproved {
                plugin: plugin.to_string(),
            });
        }
        Ok(PluginCommand {
            program,
            args: self.spec.args.clone(),
            env: self.plugin_env(),
        })
    }

    /// The whole environment of the plugin: the resolved environment, `PATH` with the
    /// extra directories, `exec.env`, `KUBERNETES_EXEC_INFO` and `KUBECONFIG`.
    fn plugin_env(&self) -> Vec<(OsString, SecretString)> {
        let mut env: Vec<(OsString, SecretString)> = self
            .options
            .env
            .iter_exposed()
            .filter(|(name, _)| *name != "PATH")
            .map(|(name, value)| (OsString::from(name), SecretString::from(value.to_string())))
            .collect();
        let mut set = |name: &str, value: SecretString| {
            env.retain(|(existing, _)| existing.as_os_str() != name);
            env.push((OsString::from(name), value));
        };
        if let Some(path) = path::plugin_path_value(&self.options.env, &self.options.extra_path)
            && let Some(path) = path.to_str()
        {
            set("PATH", SecretString::from(path.to_string()));
        }
        for variable in &self.spec.env {
            set(&variable.name, variable.value.clone());
        }
        set(
            "KUBERNETES_EXEC_INFO",
            SecretString::from(exec_info_json(&self.spec, &self.target)),
        );
        if !self.kubeconfig_files.is_empty() {
            let files = std::env::join_paths(&self.kubeconfig_files)
                .ok()
                .and_then(|files| files.into_string().ok());
            match files {
                Some(files) => set("KUBECONFIG", SecretString::from(files)),
                // A path that holds a `:` (not on Windows), or that is not UTF-8.
                None => tracing::warn!(
                    plugin = %self.plugin,
                    "the plugin runs without the KUBECONFIG of the app: a path cannot go in it"
                ),
            }
        }
        env
    }
}

/// Until when credentials obtained at `obtained_at` and expiring at `expires_at` are
/// used without a refresh: `expires_at` minus [`EXPIRY_MARGIN_MS`], but never before
/// half of their lifetime (a token valid for 60 s or less, or a plugin clock behind
/// ours, would otherwise run the plugin on every call), and never after `expires_at`.
fn usable_until(obtained_at: UnixMillis, expires_at: UnixMillis) -> UnixMillis {
    let with_margin = expires_at.saturating_sub(EXPIRY_MARGIN_MS);
    let half_life = obtained_at.saturating_add(expires_at.saturating_sub(obtained_at) / 2);
    with_margin.max(half_life).min(expires_at)
}

/// The cached credentials when they are still usable at `now`.
fn fresh_cache(state: &ExecState, now: UnixMillis) -> Option<Credentials> {
    state
        .cached
        .as_ref()
        .filter(|cached| match cached.credentials.expires_at {
            None => true,
            Some(expires_at) => now < usable_until(cached.obtained_at, expires_at),
        })
        .map(|cached| cached.credentials.clone())
}

/// What a [`RefreshReason::Unauthorized`] does when no run is going on.
///
/// The trait does not say which credentials the server refused, so the source guesses
/// from its cache: credentials that came from a refresh after a 401 are given back for
/// [`UNAUTHORIZED_GRACE_MS`] (the 401 most likely answered a request sent with the
/// older ones), and refused after that (the server rejects the new ones as well: user
/// not mapped, wrong audience), which latches [`AuthError::Unauthorized`] until
/// [`RefreshReason::UserRetry`] instead of running the plugin on every request.
fn unauthorized_step(state: &ExecState, now: UnixMillis) -> UnauthorizedStep {
    match &state.cached {
        Some(cached) if cached.after_unauthorized && fresh_cache(state, now).is_some() => {
            if now.saturating_sub(cached.obtained_at) < UNAUTHORIZED_GRACE_MS {
                UnauthorizedStep::UseCache
            } else {
                UnauthorizedStep::Latch
            }
        }
        _ => UnauthorizedStep::Run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(
        obtained_at: UnixMillis,
        expires_at: Option<UnixMillis>,
        after: bool,
    ) -> ExecState {
        ExecState {
            cached: Some(Cached {
                credentials: Credentials {
                    expires_at,
                    ..Credentials::bearer("witness")
                },
                obtained_at,
                after_unauthorized: after,
            }),
            ..ExecState::default()
        }
    }

    #[test]
    fn long_lived_credentials_are_refreshed_a_margin_before_expiry() {
        let hour = 3_600_000;
        assert_eq!(usable_until(0, hour), hour - EXPIRY_MARGIN_MS);
    }

    #[test]
    fn short_lived_credentials_are_used_for_half_their_life() {
        assert_eq!(usable_until(1_000, 31_000), 16_000);
        assert_eq!(usable_until(0, 45_000), 22_500);
        // A plugin clock ahead of ours (expiry already past by our clock).
        assert_eq!(usable_until(10_000, 5_000), 5_000);
    }

    #[test]
    fn a_fresh_30_second_token_is_cached() {
        let state = state_with(0, Some(30_000), false);
        assert!(fresh_cache(&state, 10_000).is_some());
        assert!(fresh_cache(&state, 15_000).is_none());
        let forever = state_with(0, None, false);
        assert!(fresh_cache(&forever, i64::MAX).is_some());
    }

    #[test]
    fn repeated_401s_latch_after_the_grace_window() {
        let hour = 3_600_000;
        let ordinary = state_with(0, Some(hour), false);
        assert_eq!(unauthorized_step(&ordinary, 1_000), UnauthorizedStep::Run);
        let after_401 = state_with(0, Some(hour), true);
        assert_eq!(
            unauthorized_step(&after_401, 1_000),
            UnauthorizedStep::UseCache
        );
        assert_eq!(
            unauthorized_step(&after_401, UNAUTHORIZED_GRACE_MS),
            UnauthorizedStep::Latch
        );
        // Expired credentials are obtained again whatever their origin.
        assert_eq!(unauthorized_step(&after_401, hour), UnauthorizedStep::Run);
        assert_eq!(
            unauthorized_step(&ExecState::default(), 0),
            UnauthorizedStep::Run
        );
    }
}
