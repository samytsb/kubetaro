//! The `kd-io` thread of the live host: a current-thread tokio runtime that connects
//! to the context and runs the watches.
//!
//! One connection attempt goes through these steps, each reported to the engine
//! thread as a [`ConnectionUpdate`]:
//!
//! 1. the environment of exec plugins (login shell, at most 3 s) and the partition key
//!    computed again with it;
//! 2. the exec approval: a plugin never approved waits for the UI;
//! 3. the credentials (the plugin runs; its stderr, URL and device code are shown);
//! 4. the transport and SelfSubjectReview: the store moves to the sub-partition of the
//!    confirmed identity (a plugin that runs again on a 401 and fails gets the banner of
//!    step 3, with the stderr of that run);
//! 5. ESO discovery, then the watches ([`super::watches::WatchSet`]) and the
//!    periodic readings of the overview (`super::overview_io`).
//!
//! The assistant runs beside (`super::assistant_io`): its service task is spawned once,
//! and the reads of its questions use the transport of the session while one runs.
//!
//! While the session runs, step 4 is asked again each time the credentials were renewed
//! (`renewed_as_another`): those of another user end the session, and the next attempt
//! moves the store.
//!
//! A network failure is tried again after [`crate::live::LiveTuning::reconnect_after`];
//! a credential failure waits for "Réessayer" (an exec plugin that failed or went
//! interactive is never run again by itself). The plugin of a retry runs in step 3 of
//! the next attempt, where "Annuler" and shutdown are still read.
//!
//! "Lancer dans un terminal" ([`ConnectionCommand::RunLoginInTerminal`]) is read while
//! the host waits after a failure, and during a session whose credentials failed to
//! refresh: the host builds the login command again from the context and the
//! environment of that failure (never from the UI), and opens it in the system
//! terminal on the blocking pool (`crate::exec_run::run_login`). Anywhere else, or for
//! a failure without a known login command, it does nothing. It never retries by
//! itself: the user clicks "Réessayer" once logged in.
//!
//! "Ajouter un dossier…" ([`ConnectionCommand::AddPluginFolder`]) is read at every step:
//! the folder, checked again (an absolute path of an existing folder that a `PATH` can
//! hold: no `:` and no line break), is searched for the plugin and kubectl after every
//! other folder. While the host waits after a failure it starts a new attempt at once,
//! as "Réessayer" does; so does a session whose credentials failed to refresh because
//! the plugin is not found (the session ends, and the next attempt builds the
//! credential source again with the folder). Anywhere else the folder is used from the
//! next attempt. A plugin found there is never approved yet: the approval of step 2 asks
//! for it before it runs.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use futures_util::FutureExt;
use futures_util::future::OptionFuture;
use kd_api::codes::param;
use kd_api::connection::{
    ConnectionFailure, ConnectionState, IdentityStatus, PluginApprovalRequest,
};
use kd_api::{Code, ConnectionCommand};
use kd_core::auth::{
    ApprovalStore, AuthOptions, LoginCommand, LoginEnvRequest, credential_source, exec_approval,
    login_command, read_login_env, relogin_command,
};
use kd_core::identity::{
    ConfirmedIdentity, EnvRecheck, IdentityCheck, IdentityError, InstallKey, PartitionKey,
    partition_after_env, self_subject_review, server_version,
};
use kd_core::live::{
    ApiTransport, AuthError, AuthProgress, CredentialSource, ExecSpec, HasCode, RefreshReason,
    ResolvedEnv, TransportError,
};
use kd_core::transport::{AuthorizedTransport, HyperTransport, TransportOptions};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use super::access_io::AccessTasks;
use super::applications_io::ApplicationReads;
use super::approvals::FileApprovals;
use super::argo_runs_io::ArgoRunsTasks;
use super::assistant_io::{self, AssistantService, AssistantSession};
use super::compare_io::CompareTasks;
use super::compliance_io::ComplianceTasks;
use super::deletion_io::DeletionTasks;
use super::detail_io::{self, DetailTasks};
use super::forward_io::ForwardTasks;
use super::helm_io::{HelmService, HelmSession};
use super::incident_io::IncidentTasks;
use super::layout::{StoreLayout, UNCONFIRMED_SUB};
use super::protected_io::{self, ProtectedTasks};
use super::reach_io::ReachTasks;
use super::rollout_io::RolloutTasks;
use super::scaling_io::ScalingTasks;
use super::scans_io::ScansTasks;
use super::second_cluster::SecondCluster;
use super::secret_values_io::{self, SecretValuesTasks};
use super::setup::{self, Startup, Target, failure_code, failure_of};
use super::sizing_io::SizingTasks;
use super::talk_io::TalkTasks;
use super::upgrade_io::UpgradeTasks;
use super::usage_history_io::UsageHistoryTasks;
use super::volume_usage_io::VolumeUsageTasks;
use super::watches::{EsoApi, WatchSet, discover_eso, discover_eso_again};
use super::{Backend, ClusterSession, ConnectionUpdate, EngineInput, Interest, IoCommand};
use crate::exec_run::{ExecEnvironment, find_kubectl, run_login};
use crate::live::{LiveConfig, PluginEnv};
use crate::protected::ProtectedTask;
use crate::secret_values::SecretValuesTask;

/// The pause before a running session asks again whose its new credentials are, while the
/// server gives no answer.
const REVIEW_AGAIN: Duration = Duration::from_secs(5);

/// The longest `installHint` kept (it comes from the kubeconfig).
const MAX_INSTALL_HINT: usize = 300;

/// Everything the I/O side needs.
pub(crate) struct IoContext {
    pub(crate) config: LiveConfig,
    pub(crate) target: Result<Target, ConnectionFailure>,
    pub(crate) key: Option<Arc<InstallKey>>,
    pub(crate) startup: Startup,
    /// The startup store held a snapshot (shown as cache before any connection).
    pub(crate) had_cache: bool,
    pub(crate) backend: Backend,
    pub(crate) inputs: Sender<EngineInput>,
    /// The bounded channel of the log streams news.
    pub(crate) stream_news: tokio::sync::mpsc::Sender<super::StreamNews>,
    pub(crate) commands: UnboundedReceiver<IoCommand>,
    pub(crate) seq: Arc<AtomicU64>,
    /// The jobs of the assistant (its service task reads them).
    pub(crate) assistant_jobs: UnboundedReceiver<crate::assistant_host::AssistantJob>,
    /// The shells of the panel.
    pub(crate) shells: Arc<crate::shell_sessions::Sessions>,
    /// The files of the containers.
    pub(crate) files: super::files_io::FilesService,
    /// The changes of the releases.
    pub(crate) helm: HelmService,
}

/// Runs the I/O side on a current-thread runtime of its own until shutdown.
pub(crate) fn run_on_own_runtime(context: IoContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_name("kd-io")
        .build();
    match runtime {
        Ok(runtime) => runtime.block_on(Io::new(context).run()),
        Err(error) => {
            tracing::error!(error = %error.kind(), "the I/O runtime could not start");
            let _ = context
                .inputs
                .send(EngineInput::Connection(ConnectionUpdate::State(
                    ConnectionState::Failed {
                        failure: failure_code(Code::ReadFailed),
                    },
                )));
        }
    }
}

/// How an attempt ended.
enum Attempt {
    /// Stop everything.
    Shutdown,
    /// The session ended to connect again at once ("Ajouter un dossier…" after its
    /// plugin was not found, or another user signed in).
    Again,
    /// The attempt failed; `automatic`: try again by itself after a while.
    Failed {
        failure: ConnectionFailure,
        automatic: bool,
    },
}

/// What is left of a command read while no session runs ([`Io::idle`]).
enum Idle {
    /// Stop everything.
    Shutdown,
    /// An answer of the UI: what it does depends on what the host waits for. Each loop names
    /// every one of them, so that a new one is decided in each.
    Connection(ConnectionCommand),
    /// Nothing.
    Done,
}

/// Where the session is after the store decision.
struct Decided {
    /// The confirmed identity, if any (RBAC messages name the user).
    identity: Option<ConfirmedIdentity>,
}

/// The state of the I/O side across attempts.
struct Io {
    config: LiveConfig,
    target: Result<Target, ConnectionFailure>,
    key: Option<Arc<InstallKey>>,
    startup: Startup,
    had_cache: bool,
    backend: Backend,
    inputs: Sender<EngineInput>,
    stream_news: tokio::sync::mpsc::Sender<super::StreamNews>,
    commands: UnboundedReceiver<IoCommand>,
    seq: Arc<AtomicU64>,
    layout: StoreLayout,
    approvals: Arc<FileApprovals>,
    /// The environment of plugins, once read.
    env: Option<(ResolvedEnv, Option<String>)>,
    /// The partition key with the resolved environment, and whether it differs from
    /// the startup one.
    partition: Option<(PartitionKey, bool)>,
    source: Option<Arc<dyn CredentialSource>>,
    /// "Réessayer" was pressed: the next attempt runs the plugin again
    /// ([`RefreshReason::UserRetry`]) instead of taking the latched failure.
    retry: bool,
    /// A plugin folder was added since the credential source was built: it looks for
    /// its program in the folders it was built with, so the next attempt builds it
    /// again.
    new_plugin_folder: bool,
    decided: Option<Decided>,
    /// The latest namespaces of interest from the engine thread.
    interest: Interest,
    /// The namespace of the context of the session.
    context_namespace: Option<String>,
    /// The namespaces to measure when the whole cluster is refused ([`Io::plan_usage`]).
    usage_namespaces: tokio::sync::watch::Sender<Vec<String>>,
    /// The deletes in flight and the exec launcher.
    protected: ProtectedTasks,
    /// The read of the values of a Secret in flight.
    secret_values: SecretValuesTasks,
    /// The read of the versions of a Deployment.
    rollout: RolloutTasks,
    argo_runs: ArgoRunsTasks,
    /// The read of the way of a request.
    reach: ReachTasks,
    /// The read of what keeps an object being deleted.
    deletion: DeletionTasks,
    /// The read of the road of a scale-up.
    scaling: ScalingTasks,
    /// The read of the Prometheus of the cluster.
    usage_history: UsageHistoryTasks,
    /// The reading of the volumes of the claims.
    volume_usage: VolumeUsageTasks,
    /// The read of the roles and the bindings.
    access: AccessTasks,
    talk: TalkTasks,
    /// The readings of what the workloads used.
    sizing: SizingTasks,
    /// The reads of the page of the upgrade.
    upgrade: UpgradeTasks,
    /// The reads of the reports of the scanners and of the policy engines.
    scans: ScansTasks,
    compliance: ComplianceTasks,
    /// The reads of the page that compares two sides.
    compare: CompareTasks,
    /// The log of the incident report.
    incident: IncidentTasks,
    /// The Applications that moved, read for what changed.
    applications: ApplicationReads,
    /// The connected session the actions of the user run in, while it runs.
    cluster_session: Option<ClusterSession>,
    /// The port-forwards (they outlive a session).
    forwards: ForwardTasks,
    /// The service of the assistant, until `run` spawns it.
    assistant: Option<AssistantService>,
    /// The session the reads of the assistant run in, and the proxy of the environment.
    assistant_session: watch::Sender<AssistantSession>,
    /// The service of the files, until `run` spawns it, and the session it reads in.
    files: Option<super::files_io::FilesService>,
    files_session: watch::Sender<Option<ClusterSession>>,
    /// The same for `helm`.
    helm: Option<HelmService>,
    helm_session: watch::Sender<Option<HelmSession>>,
}

impl Io {
    fn new(context: IoContext) -> Self {
        let layout = StoreLayout::new(&context.config.dirs);
        let approvals = Arc::new(FileApprovals::new(context.config.dirs.approvals_file()));
        let protected = ProtectedTasks::new(
            context.inputs.clone(),
            context.config.exec.launcher.clone(),
            super::shells_io::ShellTasks::new(context.shells),
            Arc::clone(&context.files.copies),
            Arc::clone(&context.helm.changes),
        );
        let secret_values = SecretValuesTasks::new(context.inputs.clone());
        let rollout = RolloutTasks::new(context.inputs.clone());
        let argo_runs = ArgoRunsTasks::new(context.inputs.clone());
        let reach = ReachTasks::new(context.inputs.clone());
        let deletion = DeletionTasks::new(context.inputs.clone());
        let scaling = ScalingTasks::new(context.inputs.clone());
        let usage_history = UsageHistoryTasks::new(context.inputs.clone());
        let volume_usage = VolumeUsageTasks::new(context.inputs.clone());
        let access = AccessTasks::new(context.inputs.clone());
        let talk = TalkTasks::new(context.inputs.clone());
        let sizing = SizingTasks::new(context.inputs.clone());
        let upgrade = UpgradeTasks::new(context.inputs.clone());
        let scans = ScansTasks::new(context.inputs.clone());
        let compliance = ComplianceTasks::new(context.inputs.clone());
        let compare = CompareTasks::new(context.inputs.clone());
        let incident = IncidentTasks::new(context.inputs.clone());
        let applications = ApplicationReads::new(context.inputs.clone());
        let forwards = ForwardTasks::new(context.inputs.clone());
        let (assistant_session, session) = watch::channel(AssistantSession::default());
        let assistant = AssistantService {
            jobs: context.assistant_jobs,
            inputs: context.inputs.clone(),
            backend: context.backend.clone(),
            key_store: Arc::clone(&context.config.key_store),
            session,
        };
        Io {
            config: context.config,
            target: context.target,
            key: context.key,
            startup: context.startup,
            had_cache: context.had_cache,
            backend: context.backend,
            inputs: context.inputs,
            stream_news: context.stream_news,
            commands: context.commands,
            seq: context.seq,
            layout,
            approvals,
            env: None,
            partition: None,
            source: None,
            retry: false,
            new_plugin_folder: false,
            decided: None,
            interest: Interest::default(),
            context_namespace: None,
            usage_namespaces: tokio::sync::watch::channel(Vec::new()).0,
            protected,
            secret_values,
            rollout,
            argo_runs,
            reach,
            deletion,
            scaling,
            usage_history,
            volume_usage,
            access,
            talk,
            sizing,
            upgrade,
            scans,
            compliance,
            compare,
            incident,
            applications,
            cluster_session: None,
            forwards,
            assistant: Some(assistant),
            assistant_session,
            files: Some(context.files),
            files_session: watch::Sender::new(None),
            helm: Some(context.helm),
            helm_session: watch::Sender::new(None),
        }
    }

    /// What an exec needs, once the environment is read and the context resolved.
    fn exec_environment(&self) -> Option<ExecEnvironment> {
        let (env, path_source) = self.env.as_ref()?;
        let target = self.target.as_ref().ok()?;
        Some(ExecEnvironment {
            env: env.clone(),
            path_source: path_source.clone(),
            kubeconfig: target.kubeconfig_files.clone(),
            context: target.name.clone(),
            settings: self.config.settings.clone(),
            platform: self.config.exec.platform,
            script_dir: self.config.exec.script_dir.clone(),
            fallback_dir: self.config.dirs.cache.join("exec"),
        })
    }

    /// Runs a confirmed protected action (or answers that it cannot run).
    fn protected_task(&mut self, task: ProtectedTask) {
        let environment = self.exec_environment();
        let session = self.cluster_session.clone();
        self.protected.execute(task, session.as_ref(), environment);
    }

    /// Reads the values of a Secret (or answers that it cannot be read now), or forgets
    /// the read in flight.
    fn secret_values_task(&mut self, task: SecretValuesTask) {
        let session = self.cluster_session.clone();
        self.secret_values.execute(task, session.as_ref());
    }

    /// Runs a port-forward task (or answers that it cannot run).
    fn forward_task(&mut self, task: crate::port_forward::ForwardTask) {
        if let crate::port_forward::ForwardTask::Start { id, run, target } = &task
            && *run > 1
            && self.context_moved()
        {
            self.forwards.refuse_changed(*id, *run, target);
            return;
        }
        let environment = self.exec_environment();
        let session = self.cluster_session.clone();
        self.forwards.execute(task, session.as_ref(), environment);
    }

    /// What `helm` runs in, while the session of `target` runs.
    fn helm_session_of(&self, target: &Target) -> Option<HelmSession> {
        Some(HelmSession {
            cluster: self.cluster_session.clone()?,
            environment: self.exec_environment()?,
            config: self.config.clone(),
            target: target.clone(),
        })
    }

    /// Whether the kubeconfig on disk now leads the context of this host to another
    /// cluster or user than the one it connected to. kubectl reads it again at every
    /// run, and nobody confirms a reconnection. A kubeconfig that cannot be read says
    /// nothing: kubectl will say why.
    fn context_moved(&self) -> bool {
        let Ok(target) = &self.target else {
            return true;
        };
        setup::moved(&self.config, target)
    }

    /// Connects, runs the session, and tries again after failures, until shutdown;
    /// then closes the shells and stops the port-forwards.
    async fn run(mut self) {
        if let Some(assistant) = self.assistant.take() {
            tokio::spawn(assistant_io::serve(assistant));
        }
        if let Some(files) = self.files.take() {
            let session = self.files_session.subscribe();
            tokio::spawn(super::files_io::serve(files, session));
        }
        if let Some(helm) = self.helm.take() {
            let session = self.helm_session.subscribe();
            tokio::spawn(super::helm_io::serve(helm, session));
        }
        loop {
            let (failure, automatic) = match self.attempt().await {
                Attempt::Shutdown => break,
                Attempt::Again => continue,
                Attempt::Failed { failure, automatic } => (failure, automatic),
            };
            tracing::info!(code = %failure.code, automatic, "connection failed");
            let offers_login = failure.login_in_terminal;
            self.update(ConnectionUpdate::State(ConnectionState::Failed { failure }));
            if !self.wait_for_retry(automatic, offers_login).await {
                break;
            }
        }
        self.protected.files.stop();
        self.protected.shells.shutdown().await;
        self.forwards.shutdown();
    }

    /// Sends an update to the engine thread.
    fn update(&self, update: ConnectionUpdate) {
        let _ = self.inputs.send(EngineInput::Connection(update));
    }

    /// Handles a command read while no session runs: what needs a session is refused or left
    /// out (the engine thread asks again once connected), what runs without one runs.
    fn idle(&mut self, command: Option<IoCommand>) -> Idle {
        match command {
            None | Some(IoCommand::Shutdown) => return Idle::Shutdown,
            Some(IoCommand::Connection(command)) => return Idle::Connection(command),
            Some(IoCommand::Detail(action)) => detail_io::refuse(&self.inputs, action),
            Some(IoCommand::Protected(task)) => self.protected_task(*task),
            Some(IoCommand::SecretValues(task)) => self.secret_values_task(task),
            Some(IoCommand::PortForward(task)) => self.forward_task(task),
            Some(IoCommand::Interest(interest)) => self.interest = interest,
            Some(_) => {}
        }
        Idle::Done
    }

    /// Waits for `future`, during which `source` may run its plugin; `None` on shutdown.
    async fn while_idle<T>(
        &mut self,
        source: &Arc<dyn CredentialSource>,
        future: impl Future<Output = T>,
    ) -> Option<T> {
        tokio::pin!(future);
        loop {
            // Result first. The credential source publishes a failed progress and sets
            // the result in one synchronous step on this current-thread runtime, so by
            // the time the UI shows that Failed (sent by the progress follower) and the
            // user answers Retry, `future` is ready. Biased, it wins: the attempt ends
            // and `wait_for_retry` reads the Retry. Unbiased, the Retry could be read
            // here first and dropped below, and the click lost.
            let command = tokio::select! {
                biased;
                result = &mut future => return Some(result),
                command = self.commands.recv() => command,
            };
            match self.idle(command) {
                Idle::Shutdown => return None,
                Idle::Done => {}
                Idle::Connection(command) => match command {
                    ConnectionCommand::Cancel => source.cancel(),
                    ConnectionCommand::RunLoginInTerminal { .. } => refuse_login_in_terminal(),
                    ConnectionCommand::AddPluginFolder { path } => {
                        self.add_plugin_folder(&path);
                    }
                    // No approval is asked, and no failure is on screen.
                    ConnectionCommand::ApprovePlugin { .. }
                    | ConnectionCommand::RejectPlugin { .. }
                    | ConnectionCommand::Retry => {}
                },
            }
        }
    }

    /// Waits for "Réessayer" (or the automatic delay); returns `false` on shutdown.
    /// `offers_login`: the failure on screen offers "Lancer dans un terminal"
    /// ([`ConnectionFailure::login_in_terminal`], set by this host).
    async fn wait_for_retry(&mut self, automatic: bool, offers_login: bool) -> bool {
        let delay = tokio::time::sleep(self.config.tuning.reconnect_after);
        tokio::pin!(delay);
        loop {
            let command = tokio::select! {
                () = &mut delay, if automatic => return true,
                command = self.commands.recv() => command,
            };
            match self.idle(command) {
                Idle::Shutdown => return false,
                Idle::Done => {}
                Idle::Connection(command) => match command {
                    ConnectionCommand::Retry => {
                        self.user_retry();
                        return true;
                    }
                    ConnectionCommand::RunLoginInTerminal { language } => {
                        self.login_in_terminal(offers_login, &language);
                    }
                    // "Ajouter un dossier…": a new attempt at once, as "Réessayer".
                    ConnectionCommand::AddPluginFolder { path } => {
                        if self.add_plugin_folder(&path) {
                            self.user_retry();
                            return true;
                        }
                    }
                    // No plugin runs and no approval is asked.
                    ConnectionCommand::ApprovePlugin { .. }
                    | ConnectionCommand::RejectPlugin { .. }
                    | ConnectionCommand::Cancel => {}
                },
            }
        }
    }

    /// "Lancer dans un terminal": opens the login command of the failure on screen in
    /// the system terminal, when `offered` (the failure offers it) and the context has a
    /// login command the host knows. The command is built again here, from the context
    /// and the environment of the failure, never taken from the UI. Otherwise nothing
    /// runs. The outcome goes to the UI as [`ConnectionUpdate::LoginInTerminal`].
    fn login_in_terminal(&self, offered: bool, language: &str) {
        let command = offered.then(|| self.login_command()).flatten();
        let (Some(command), Some(environment)) = (command, self.exec_environment()) else {
            tracing::debug!("login in a terminal refused: no failure with a known login command");
            return;
        };
        let language = kd_catalog::Locale::from_code(language).unwrap_or_default();
        let launcher = self.config.exec.launcher.clone();
        let inputs = self.inputs.clone();
        tokio::task::spawn_blocking(move || {
            let outcome = run_login(&environment, &command, language, &*launcher.0);
            let update = ConnectionUpdate::LoginInTerminal(outcome);
            let _ = inputs.send(EngineInput::Connection(update));
        });
    }

    /// The login command of the context with the environment read (the one its failure
    /// shows), if the host knows one.
    fn login_command(&self) -> Option<LoginCommand> {
        let exec = self.target.as_ref().ok()?.spec.auth.exec.as_ref()?;
        let (env, _) = self.env.as_ref()?;
        login_command(exec, env)
    }

    /// "Ajouter un dossier…": searches `path` for exec plugins and kubectl too, after
    /// every folder searched already. Returns whether the folder is searched now (added
    /// here or before); a path that is not an absolute path of an existing folder that
    /// a `PATH` can hold (no `:` and no line break) is refused (nothing changes, a debug
    /// log line). The program of a plugin found there is not approved yet: the approval
    /// asks for it before it runs.
    fn add_plugin_folder(&mut self, path: &str) -> bool {
        let Some(added) = add_plugin_folder(&mut self.config.settings.extra_path, path) else {
            return false;
        };
        if added {
            self.new_plugin_folder = true;
            // kubectl may be there too (exec, port-forward).
            if let Some((env, path_source)) = &self.env {
                let kubectl_found =
                    find_kubectl(env, &self.config.settings, self.config.exec.platform).is_some();
                let _ = self.inputs.send(EngineInput::ExecReady {
                    kubectl_found,
                    path_source: path_source.clone(),
                });
            }
        }
        true
    }

    /// "Réessayer": the only way to run again a plugin that failed. It runs in
    /// [`Io::credentials`] of the next attempt, never here: while it runs, "Annuler",
    /// shutdown and a context switch must still be read.
    fn user_retry(&mut self) {
        self.retry = true;
        if self.target.is_err() {
            // The kubeconfig may have been fixed meanwhile.
            self.target = setup::load(&self.config).and_then(|kubeconfig| {
                setup::resolve(
                    &kubeconfig,
                    self.config.context.as_deref(),
                    self.key.as_deref(),
                )
            });
        }
        // A login shell that timed out is read again.
        if self.env.as_ref().is_some_and(|(env, _)| env.is_empty()) {
            self.env = None;
        }
    }

    /// One connection attempt; returns only on failure, shutdown or
    /// [`Attempt::Again`].
    async fn attempt(&mut self) -> Attempt {
        let target = match &self.target {
            Ok(target) => target.clone(),
            Err(failure) => {
                return Attempt::Failed {
                    failure: failure.clone(),
                    automatic: false,
                };
            }
        };
        self.update(ConnectionUpdate::Context {
            name: target.name.clone(),
            kubeconfig_files: target.kubeconfig_files.clone(),
        });
        self.update(ConnectionUpdate::Namespace(target.spec.namespace.clone()));
        self.update(ConnectionUpdate::TlsVerificationDisabled(
            target.spec.target.is_insecure(),
        ));
        self.update(ConnectionUpdate::State(ConnectionState::Starting));

        let (env, path_source) = match self.environment().await {
            Some(env) => env,
            None => return Attempt::Shutdown,
        };
        let proxy_env = env.proxy_env();
        self.assistant_session
            .send_modify(|session| session.proxy_env = proxy_env);
        let _ = self.inputs.send(EngineInput::ExecReady {
            kubectl_found: find_kubectl(&env, &self.config.settings, self.config.exec.platform)
                .is_some(),
            path_source: path_source.clone(),
        });
        self.recheck_partition(&target, &env);

        let source = match self.credentials(&target, &env, path_source).await {
            Ok(Some(source)) => source,
            Ok(None) => return Attempt::Shutdown,
            Err(failure) => {
                return Attempt::Failed {
                    failure,
                    automatic: false,
                };
            }
        };

        let transport = match transport_to(&self.backend, &target, &env, &source) {
            Ok(transport) => transport,
            Err(failure) => {
                return Attempt::Failed {
                    failure,
                    automatic: false,
                };
            }
        };

        match self
            .confirm_identity(&target, &env, &source, &transport)
            .await
        {
            Ok(true) => {}
            Ok(false) => return Attempt::Shutdown,
            Err(attempt) => return attempt,
        }
        // Every renewal after the review counts: it can bring another user.
        let progress = source.progress();

        let Some(eso) = self.while_idle(&source, discover_eso(&*transport)).await else {
            return Attempt::Shutdown;
        };
        self.tell_eso(&eso, &transport, &target.name);

        self.update(ConnectionUpdate::State(ConnectionState::Connected));
        let identity = self
            .decided
            .as_ref()
            .and_then(|decided| decided.identity.clone());
        let another_user = renewed_as_another(
            progress,
            Arc::clone(&transport),
            identity.clone(),
            self.inputs.clone(),
            REVIEW_AGAIN,
        );
        let cluster_session = ClusterSession {
            transport: Arc::clone(&transport),
            context: target.name.clone(),
            user: identity.as_ref().map(|identity| identity.username.clone()),
        };
        let mut detail = DetailTasks::new(
            cluster_session.clone(),
            self.inputs.clone(),
            self.stream_news.clone(),
            eso_version(&eso),
        );
        let find_eso = (eso == EsoApi::Unknown).then(|| {
            let transport = Arc::clone(&transport);
            async move { discover_eso_again(&*transport).await }
        });
        // The generic browser: discovery now, its tables when the engine thread asks.
        // Discovery tells the readings which CRDs the cluster serves.
        let served_crds = kd_core::overview::ServedCrds::new();
        let (metrics_found, metrics_served) =
            tokio::sync::watch::channel(kd_core::usage::MetricsServed::Unknown);
        let mut kinds = super::kinds_io::KindTasks::new(
            cluster_session.clone(),
            self.inputs.clone(),
            served_crds.clone(),
            metrics_found,
        );
        let transport_for_probes = Arc::clone(&transport);
        let transport_for_usage = Arc::clone(&transport);
        let mut watches = WatchSet::new(super::watches::WatchSetParts {
            transport,
            inputs: self.inputs.clone(),
            seq: Arc::clone(&self.seq),
            tuning: self.config.tuning.clone(),
            eso,
            context: target.name.clone(),
            context_namespace: target.spec.namespace.clone(),
            fallback_namespaces: self.config.fallback_namespaces.clone(),
            namespace_cap: usize::try_from(self.config.settings.namespace_cap)
                .unwrap_or(usize::MAX),
            identity,
        });
        watches.set_interest(self.interest.clone());
        // The overview readings share the LIST cap of the watches.
        let probes = super::overview_io::start_probes(
            transport_for_probes,
            watches.scheduler(),
            self.config.tuning.overview_probe_every,
            served_crds,
            self.inputs.clone(),
        );
        self.context_namespace = target.spec.namespace.clone();
        self.plan_usage();
        let usage = super::overview_io::start_usage(
            transport_for_usage,
            watches.scheduler(),
            self.config.tuning.usage_every,
            metrics_served,
            self.usage_namespaces.subscribe(),
            self.inputs.clone(),
        );
        let assistant_transport = Arc::clone(&cluster_session.transport);
        self.assistant_session
            .send_modify(|session| session.transport = Some(assistant_transport));
        self.cluster_session = Some(cluster_session);
        self.files_session
            .send_replace(self.cluster_session.clone());
        self.helm_session
            .send_replace(self.helm_session_of(&target));
        let ended = self
            .session(
                &mut watches,
                &mut detail,
                &mut kinds,
                &source,
                another_user,
                find_eso,
            )
            .await;
        for readings in [probes, usage].into_iter().flatten() {
            readings.abort();
        }
        drop(kinds);
        self.cluster_session = None;
        self.files_session.send_replace(None);
        self.helm_session.send_replace(None);
        self.assistant_session
            .send_modify(|session| session.transport = None);
        self.protected.end_session();
        self.secret_values.end_session();
        self.rollout.cancel();
        self.argo_runs.cancel();
        self.reach.cancel();
        self.deletion.cancel();
        self.scaling.cancel();
        self.usage_history.cancel();
        self.volume_usage.end_session();
        self.access.cancel();
        self.talk.cancel();
        self.sizing.cancel();
        self.upgrade.cancel();
        self.scans.cancel();
        self.compliance.cancel();
        self.compare.cancel();
        self.incident.cancel();
        self.applications.cancel();
        detail.end(Code::WatchUnreachable);
        drop(watches);
        ended
    }

    /// Says what the cluster serves of External Secrets, and reads its release.
    fn tell_eso(&self, eso: &EsoApi, transport: &Arc<dyn ApiTransport>, context: &str) {
        self.update(ConnectionUpdate::EsoApi(eso_state(eso)));
        // The release of the ESO controller, for the diagnostic report (best effort, in
        // the background: the watches do not wait for it).
        if *eso == EsoApi::Absent {
            self.update(ConnectionUpdate::EsoRelease(
                kd_api::connection::EsoRelease::NotFound,
            ));
        } else {
            let release_transport = Arc::clone(transport);
            let inputs = self.inputs.clone();
            tokio::spawn(async move {
                let read = super::eso_release::read_eso_release(&*release_transport);
                let release = tokio::time::timeout(ESO_RELEASE_DEADLINE, read)
                    .await
                    .unwrap_or(kd_api::connection::EsoRelease::Failed {
                        code: Code::WatchUnreachable,
                    });
                let update = ConnectionUpdate::EsoRelease(release);
                let _ = inputs.send(EngineInput::Connection(update));
            });
        }
        match eso {
            EsoApi::Absent => {
                let _ = self.inputs.send(EngineInput::Notice {
                    code: Code::WatchEsoAbsent,
                    params: kd_core::live::params_of([(param::CONTEXT, Some(context.to_string()))]),
                });
            }
            EsoApi::Unsupported { version } => {
                let _ = self.inputs.send(EngineInput::Notice {
                    code: Code::WatchEsoVersionUnsupported,
                    params: kd_core::live::params_of([(param::VERSION, Some(version.clone()))]),
                });
            }
            EsoApi::Served { .. } | EsoApi::Unknown => {}
        }
    }

    /// The namespaces whose Pods are measured when the whole cluster is refused: those the
    /// watches read then, in the same order and within the same cap.
    fn plan_usage(&self) {
        let picked: Vec<String> = self
            .interest
            .picked
            .iter()
            .chain(&self.config.fallback_namespaces)
            .cloned()
            .collect();
        let others: Vec<String> = self.interest.namespaces.iter().cloned().collect();
        let plan = kd_core::identity::plan_namespaces(
            self.context_namespace.as_deref(),
            &picked,
            &others,
            usize::try_from(self.config.settings.namespace_cap).unwrap_or(usize::MAX),
        );
        self.usage_namespaces.send_replace(plan.tracked().to_vec());
    }

    /// Runs the watches until shutdown (or [`Attempt::Again`], once `another_user` ends),
    /// handling the commands of the UI. `find_eso` finds what the cluster serves of External
    /// Secrets, when the start of the session could not.
    async fn session(
        &mut self,
        watches: &mut WatchSet,
        detail: &mut DetailTasks,
        kinds: &mut super::kinds_io::KindTasks,
        source: &Arc<dyn CredentialSource>,
        another_user: impl Future<Output = ()>,
        find_eso: Option<impl Future<Output = EsoApi>>,
    ) -> Attempt {
        tokio::pin!(another_user);
        let find_eso = OptionFuture::from(find_eso).fuse();
        tokio::pin!(find_eso);
        loop {
            tokio::select! {
                command = self.commands.recv() => match command {
                    None | Some(IoCommand::Shutdown) => return Attempt::Shutdown,
                    Some(IoCommand::Interest(interest)) => {
                        self.interest = interest.clone();
                        self.plan_usage();
                        watches.set_interest(interest);
                    }
                    Some(IoCommand::RestartWatches) => watches.restart_all(),
                    Some(IoCommand::Detail(action)) => detail.execute(action),
                    Some(IoCommand::Kinds(action)) => kinds.execute(action),
                    Some(IoCommand::Rollout(task)) => {
                        self.rollout.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::ArgoRuns(task)) => {
                        self.argo_runs.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Access(task)) => {
                        self.access.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Talk(task)) => {
                        self.talk.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Sizing(task)) => {
                        self.sizing.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Upgrade(task)) => {
                        self.upgrade.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Incident(task)) => {
                        self.incident.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Compliance(task)) => {
                        self.compliance.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Scans(task)) => {
                        self.scans.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Compare(task)) => {
                        let second = || {
                            Some(SecondCluster {
                                config: self.config.clone(),
                                env: self.env.clone()?,
                                approvals: Arc::clone(&self.approvals),
                                backend: self.backend.clone(),
                            })
                        };
                        let session = self.cluster_session.as_ref();
                        self.compare.execute(task, session, second);
                    }
                    Some(IoCommand::Reach(task)) => {
                        self.reach.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Deletion(task)) => {
                        self.deletion.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Scaling(task)) => {
                        self.scaling.execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::UsageHistory(task)) => {
                        self.usage_history
                            .execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::VolumeUsage(task)) => {
                        self.volume_usage
                            .execute(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::VolumeWatch(task)) => {
                        self.volume_usage.watch(task, self.cluster_session.as_ref());
                    }
                    Some(IoCommand::Applications(keys)) => {
                        let session = self.cluster_session.as_ref();
                        self.applications.read(keys, session, watches.scheduler());
                    }
                    Some(IoCommand::Protected(task)) => self.protected_task(*task),
                    Some(IoCommand::SecretValues(task)) => self.secret_values_task(task),
                    Some(IoCommand::PortForward(task)) => self.forward_task(task),
                    Some(IoCommand::Connection(ConnectionCommand::Cancel)) => source.cancel(),
                    Some(IoCommand::Connection(ConnectionCommand::Retry)) => {
                        let source = Arc::clone(source);
                        tokio::spawn(async move {
                            let _ = source.refresh(RefreshReason::UserRetry).await;
                        });
                    }
                    // The refresh of a running session failed: its banner (from the
                    // progress follower) offers the login command.
                    Some(IoCommand::Connection(ConnectionCommand::RunLoginInTerminal {
                        language,
                    })) => {
                        let offered = matches!(
                            &*source.progress().borrow(),
                            AuthProgress::Failed { code, .. } if offers_relogin(*code)
                        );
                        self.login_in_terminal(offered, &language);
                    }
                    // The refresh of a running session did not find its plugin: the
                    // session ends and a new attempt starts at once, as after a failure
                    // (its credential source is built again with the folder, and the
                    // approval asks for the program found there). Otherwise the folder
                    // is used from the next attempt (kubectl from now on).
                    Some(IoCommand::Connection(ConnectionCommand::AddPluginFolder { path })) => {
                        let not_found = matches!(
                            &*source.progress().borrow(),
                            AuthProgress::Failed { code: Code::AuthPluginNotFound, .. }
                        );
                        if self.add_plugin_folder(&path) && not_found {
                            self.user_retry();
                            return Attempt::Again;
                        }
                    }
                    Some(IoCommand::Connection(_)) => {}
                },
                note = watches.next_note() => watches.handle_note(note),
                Some(eso) = &mut find_eso => {
                    if let Some(session) = &self.cluster_session {
                        self.tell_eso(&eso, &session.transport, &session.context);
                    }
                    detail.set_eso_version(eso_version(&eso));
                    watches.set_eso(eso);
                }
                () = &mut another_user => {
                    tracing::info!("another user signed in: the session starts over");
                    return Attempt::Again;
                }
            }
        }
    }

    /// The environment of plugins, read once (login shell or fixed); `None` on
    /// shutdown while waiting.
    async fn environment(&mut self) -> Option<(ResolvedEnv, Option<String>)> {
        if let Some(env) = &self.env {
            return Some(env.clone());
        }
        // Its own copy: the commands read meanwhile change `self`.
        let source = self.config.env.clone();
        let reading = read_plugin_env(&source).fuse();
        tokio::pin!(reading);
        let read = loop {
            tokio::select! {
                read = &mut reading => break read,
                command = self.commands.recv() => match command {
                    // No session and no environment yet: the actions are refused.
                    Some(IoCommand::Protected(task)) => protected_io::refuse(&self.inputs, *task),
                    Some(IoCommand::SecretValues(task)) => {
                        secret_values_io::refuse(&self.inputs, task);
                    }
                    // A start is refused too, a stop runs.
                    Some(IoCommand::PortForward(task)) => self.forwards.execute(task, None, None),
                    command => match self.idle(command) {
                        Idle::Shutdown => return None,
                        Idle::Done => {}
                        Idle::Connection(command) => match command {
                            ConnectionCommand::RunLoginInTerminal { .. } => {
                                refuse_login_in_terminal();
                            }
                            // For this attempt already: its plugin is looked for once the
                            // environment is read.
                            ConnectionCommand::AddPluginFolder { path } => {
                                let folders = &mut self.config.settings.extra_path;
                                if add_plugin_folder(folders, &path) == Some(true) {
                                    self.new_plugin_folder = true;
                                }
                            }
                            // No plugin runs, no approval is asked, no failure is on screen.
                            ConnectionCommand::ApprovePlugin { .. }
                            | ConnectionCommand::RejectPlugin { .. }
                            | ConnectionCommand::Cancel
                            | ConnectionCommand::Retry => {}
                        },
                    },
                },
            }
        };
        self.env = Some(read.clone());
        Some(read)
    }

    /// Computes the partition key again with the resolved environment and saves the
    /// fingerprint for the next session ([`LiveConfig::keep_last_opened`]).
    fn recheck_partition(&mut self, target: &Target, env: &ResolvedEnv) {
        if self.partition.is_some() {
            return;
        }
        let Some(key) = &self.key else {
            return;
        };
        match partition_after_env(key, &target.spec, self.startup.saved.as_ref(), env) {
            Ok(resolved) => {
                if self.config.keep_last_opened
                    && let Some(tag) = &target.tag
                    && let Err(error) = self.layout.save_fingerprint(tag, &resolved.fingerprint)
                {
                    tracing::warn!(error = %error.kind(), "fingerprint not saved");
                }
                let differs = matches!(resolved.recheck, EnvRecheck::Differs { .. });
                if differs {
                    tracing::info!("identity variables changed since the last session");
                }
                self.partition = Some((resolved.key, differs));
            }
            Err(error) => tracing::warn!(code = %error.code(), "no partition key"),
        }
    }

    /// The credential source, after the approval of its plugin; `Ok(None)` on
    /// shutdown.
    async fn credentials(
        &mut self,
        target: &Target,
        env: &ResolvedEnv,
        path_source: Option<String>,
    ) -> Result<Option<Arc<dyn CredentialSource>>, ConnectionFailure> {
        if std::mem::take(&mut self.new_plugin_folder) {
            // Built again below with every folder (its follower ends with it).
            self.source = None;
        }
        let options = AuthOptions {
            env: env.clone(),
            extra_path: self.config.settings.extra_path.clone(),
            plugin_timeout: self.config.tuning.plugin_timeout,
            interactive_timeout: self.config.tuning.interactive_timeout,
            approvals: Arc::clone(&self.approvals) as Arc<dyn ApprovalStore>,
            path_source,
        };
        if !self.approve(target, &options, env).await? {
            return Ok(None);
        }
        let source = match &self.source {
            Some(source) => Arc::clone(source),
            None => {
                let source = credential_source(&target.spec, options)
                    .map_err(|error| auth_failure(target, env, &error, Vec::new()))?;
                self.follow_progress(target, env, &source);
                self.source = Some(Arc::clone(&source));
                source
            }
        };
        let plugin = target
            .spec
            .auth
            .exec
            .as_ref()
            .map(|exec| exec.plugin_name());
        self.update(ConnectionUpdate::State(ConnectionState::Connecting {
            plugin,
            stderr_tail: Vec::new(),
        }));
        // After "Réessayer" the plugin runs again; otherwise a latched failure is given
        // back as it is.
        let retry = std::mem::take(&mut self.retry);
        let current = if retry {
            source.refresh(RefreshReason::UserRetry)
        } else {
            source.current()
        };
        let Some(result) = self.while_idle(&source, current).await else {
            return Ok(None);
        };
        match result {
            Ok(_) => Ok(Some(source)),
            Err(error) => {
                let stderr_tail = failed_stderr_tail(&*source, &error);
                Err(auth_failure(target, env, &error, stderr_tail))
            }
        }
    }

    /// Asks the UI to approve the exec plugin when it is not approved yet. Returns
    /// `Ok(false)` on shutdown, an error when the plugin is missing or rejected.
    async fn approve(
        &mut self,
        target: &Target,
        options: &AuthOptions,
        env: &ResolvedEnv,
    ) -> Result<bool, ConnectionFailure> {
        // Nothing ran: no stderr.
        let approval = exec_approval(&target.spec, options)
            .map_err(|error| auth_failure(target, env, &error, Vec::new()))?;
        let Some(approval) = approval else {
            return Ok(true);
        };
        if approval.approved {
            return Ok(true);
        }
        let request = PluginApprovalRequest {
            context: target.name.clone(),
            plugin: approval.plugin.clone(),
            program: approval.program.display().to_string(),
            kubeconfig_file: approval.kubeconfig_file.display().to_string(),
            fingerprint: approval.fingerprint.0.clone(),
        };
        self.update(ConnectionUpdate::State(ConnectionState::AwaitingApproval {
            plugin: approval.plugin.clone(),
        }));
        self.update(ConnectionUpdate::Approval(Some(request)));
        let rejected = || {
            let mut failure = failure_code(Code::AuthPluginNotApproved);
            failure
                .params
                .insert(param::PLUGIN.to_string(), approval.plugin.clone());
            failure
        };
        loop {
            let command = self.commands.recv().await;
            let command = match self.idle(command) {
                Idle::Shutdown => return Ok(false),
                Idle::Done => continue,
                Idle::Connection(command) => command,
            };
            match command {
                ConnectionCommand::ApprovePlugin { fingerprint }
                    if fingerprint == approval.fingerprint.0 =>
                {
                    self.update(ConnectionUpdate::Approval(None));
                    if let Err(error) = self.approvals.approve(&approval.fingerprint) {
                        tracing::warn!(error = %error.kind(), "approval not saved");
                    }
                    tracing::info!(plugin = %approval.plugin, "exec plugin approved");
                    return Ok(true);
                }
                ConnectionCommand::RejectPlugin { fingerprint }
                    if fingerprint == approval.fingerprint.0 =>
                {
                    self.update(ConnectionUpdate::Approval(None));
                    return Err(rejected());
                }
                ConnectionCommand::Cancel => {
                    self.update(ConnectionUpdate::Approval(None));
                    return Err(rejected());
                }
                ConnectionCommand::RunLoginInTerminal { .. } => refuse_login_in_terminal(),
                // Used from the next attempt: this approval is for the program found
                // without it.
                ConnectionCommand::AddPluginFolder { path } => {
                    self.add_plugin_folder(&path);
                }
                // The answer to another approval, or no failure on screen.
                ConnectionCommand::ApprovePlugin { .. }
                | ConnectionCommand::RejectPlugin { .. }
                | ConnectionCommand::Retry => {}
            }
        }
    }

    /// Follows the progress of the credential source: plugin stderr, URL and device
    /// code, refreshes of a running session.
    fn follow_progress(
        &self,
        target: &Target,
        env: &ResolvedEnv,
        source: &Arc<dyn CredentialSource>,
    ) {
        let relogin = target
            .spec
            .auth
            .exec
            .as_ref()
            .map(|exec| Relogin::of(exec, env));
        spawn_progress_follower(
            source.progress(),
            self.inputs.clone(),
            target.name.clone(),
            relogin,
        );
    }

    /// SelfSubjectReview, then the store decision (unless the identity is the one of the
    /// session before). `Ok(false)` on shutdown; `Err` with the attempt outcome on a failure
    /// that stops the attempt.
    async fn confirm_identity(
        &mut self,
        target: &Target,
        env: &ResolvedEnv,
        source: &Arc<dyn CredentialSource>,
        transport: &Arc<dyn ApiTransport>,
    ) -> Result<bool, Attempt> {
        let review = self_subject_review(&**transport);
        let Some(result) = self.while_idle(source, review).await else {
            return Ok(false);
        };
        let check = match result {
            Ok(check) => Some(check),
            Err(error) => {
                let code = error.code();
                if is_network_code(code) || code.family() == kd_api::codes::CodeFamily::Auth {
                    return Err(Attempt::Failed {
                        failure: identity_failure(target, env, &**source, &error),
                        automatic: is_network_code(code),
                    });
                }
                tracing::info!(code = %code, "identity not confirmed");
                None
            }
        };
        // The server version, for the diagnostic report (best effort).
        let version_transport = Arc::clone(transport);
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            if let Ok(version) = server_version(&*version_transport).await {
                let update = ConnectionUpdate::ServerVersion(version.git_version);
                let _ = inputs.send(EngineInput::Connection(update));
            }
        });
        let confirmed = match &check {
            Some(IdentityCheck::Confirmed(identity)) => Some(identity.clone()),
            _ => None,
        };
        // A forward is never made again as somebody else.
        let user = confirmed.as_ref().map(|identity| identity.username.clone());
        let _ = self.inputs.send(EngineInput::PortForward(
            crate::port_forward::ForwardInput::SignedIn { user },
        ));
        if self
            .decided
            .as_ref()
            .is_none_or(|decided| decided.identity != confirmed)
        {
            self.decide_store(check.as_ref(), confirmed);
        }
        Ok(true)
    }

    /// Opens the sub-partition of the identity `confirmed` by `check` and tells the UI
    /// whether what it shows was this identity's own: the cache of the start, then the data
    /// of the session before.
    fn decide_store(
        &mut self,
        check: Option<&IdentityCheck>,
        confirmed: Option<ConfirmedIdentity>,
    ) {
        let before = self.decided.take();
        let sub = match (&confirmed, &self.key) {
            (Some(identity), Some(key)) => identity.sub_partition(key),
            _ => UNCONFIRMED_SUB.to_string(),
        };
        let target_store = self.partition.as_ref().and_then(|(partition, _)| {
            if let Err(error) = self.layout.set_latest_sub(partition, &sub) {
                tracing::warn!(error = %error.kind(), "partition folder not written");
            }
            self.layout.store_file(partition, &sub)
        });
        let env_differs = self.partition.as_ref().is_some_and(|(_, differs)| *differs);
        // Another identity never goes on with the engine of the one before, stored or not.
        let moved = before.is_some() || target_store != self.startup.store;
        if moved {
            let _ = self.inputs.send(EngineInput::Rebuild {
                store: target_store,
            });
        }
        let hidden = match before {
            Some(before) => before.identity.is_some(),
            None => self.had_cache && (moved || env_differs),
        };
        let identity = match (&confirmed, check) {
            (Some(identity), _) if hidden => IdentityStatus::Different {
                user: identity.username.clone(),
                groups: identity.groups.clone(),
            },
            (Some(identity), _) => IdentityStatus::Confirmed {
                user: identity.username.clone(),
                groups: identity.groups.clone(),
            },
            (None, Some(IdentityCheck::Unavailable)) => IdentityStatus::Unavailable,
            (None, _) => IdentityStatus::Unconfirmed,
        };
        self.update(ConnectionUpdate::Identity(identity));
        self.decided = Some(Decided {
            identity: confirmed,
        });
    }
}

/// The transport to the server of `target`.
pub(super) fn transport_to(
    backend: &Backend,
    target: &Target,
    env: &ResolvedEnv,
    source: &Arc<dyn CredentialSource>,
) -> Result<Arc<dyn ApiTransport>, ConnectionFailure> {
    match backend {
        Backend::InProcess(server) => Ok(Arc::new(AuthorizedTransport::new(
            Arc::clone(server),
            Arc::clone(source),
        ))),
        Backend::Network => {
            let options = TransportOptions {
                proxy_env: env.proxy_env(),
                ..TransportOptions::default()
            };
            HyperTransport::new(target.spec.target.clone(), Arc::clone(source), options)
                .map(|transport| Arc::new(transport) as Arc<dyn ApiTransport>)
                .map_err(|error| failure_of(&error))
        }
    }
}

/// Follows the renewals of the credentials of a running session, whose user is `user`. After
/// each one the cluster is asked whose they are, and only then is the session said to be
/// connected again: what was confirmed as `user` waits for the answer (asked again after
/// `pause` while none is sure). Ends when it is somebody else.
async fn renewed_as_another(
    mut progress: watch::Receiver<AuthProgress>,
    transport: Arc<dyn ApiTransport>,
    user: Option<ConfirmedIdentity>,
    inputs: Sender<EngineInput>,
    pause: Duration,
) {
    while progress.changed().await.is_ok() {
        // `Failed` waits for the next renewal: the progress follower says it.
        while matches!(*progress.borrow_and_update(), AuthProgress::Idle) {
            let review = self_subject_review(&*transport).await;
            let no_answer = matches!(&review, Err(error) if gives_no_answer(error.code()));
            // Renewed again meanwhile, maybe by the review itself: the answer may be about the
            // ones before.
            if no_answer || progress.has_changed().unwrap_or(false) {
                tokio::time::sleep(pause).await;
                continue;
            }
            let confirmed = match review {
                Ok(IdentityCheck::Confirmed(identity)) => Some(identity),
                Ok(IdentityCheck::Unavailable) | Err(_) => None,
            };
            if confirmed != user {
                return;
            }
            let connected = ConnectionUpdate::State(ConnectionState::Connected);
            let _ = inputs.send(EngineInput::Connection(connected));
            break;
        }
    }
}

/// Whether a review that failed with `code` says nothing of the user: the server was not
/// reached, is too busy, or refused credentials that are renewed.
fn gives_no_answer(code: Code) -> bool {
    is_network_code(code)
        || code == Code::WatchThrottled
        || code.family() == kd_api::codes::CodeFamily::Auth
}

/// Sends the progress of a credential source to the engine thread as connection states,
/// until the engine thread is gone or the source is dropped. The credentials obtained are
/// not one: the attempt goes on, or [`renewed_as_another`] says that the session does.
///
/// The watch keeps only the latest value, so this task may never see a `Connecting`
/// (a plugin that prints and exits at once, a busy machine): the stderr of a failure
/// comes from `Failed` itself, never from an earlier state.
fn spawn_progress_follower(
    mut progress: watch::Receiver<AuthProgress>,
    inputs: Sender<EngineInput>,
    context: String,
    relogin: Option<Relogin>,
) {
    tokio::spawn(async move {
        while progress.changed().await.is_ok() {
            let state = match &*progress.borrow_and_update() {
                AuthProgress::Idle => continue,
                AuthProgress::Connecting {
                    plugin,
                    stderr_tail,
                    ..
                } => ConnectionState::Connecting {
                    plugin: plugin.clone(),
                    stderr_tail: stderr_tail.clone(),
                },
                AuthProgress::Interactive {
                    plugin,
                    url,
                    device_code,
                    stderr_tail,
                } => ConnectionState::Interactive {
                    plugin: plugin.clone(),
                    url: url.clone(),
                    device_code: device_code.clone(),
                    stderr_tail: stderr_tail.clone(),
                },
                AuthProgress::Failed {
                    code,
                    params,
                    stderr_tail,
                } => {
                    let mut failure = ConnectionFailure::new(*code, params.clone());
                    // Same banner as `auth_failure`: this update can arrive after it.
                    if takes_context(failure.code) {
                        failure
                            .params
                            .insert(param::CONTEXT.to_string(), context.clone());
                    }
                    add_relogin(&mut failure, relogin.as_ref());
                    failure.stderr_tail = stderr_tail.clone();
                    ConnectionState::Failed { failure }
                }
            };
            let update = EngineInput::Connection(ConnectionUpdate::State(state));
            if inputs.send(update).is_err() {
                return;
            }
        }
    });
}

/// The failure banner of a credential error: its code and parameters, the context,
/// the re-login command and the install hint when they apply, and `stderr_tail`, the
/// stderr of the plugin run that failed (empty when none ran).
pub(super) fn auth_failure(
    target: &Target,
    env: &ResolvedEnv,
    error: &AuthError,
    stderr_tail: Vec<String>,
) -> ConnectionFailure {
    let mut failure = failure_of(error);
    if takes_context(failure.code) {
        failure
            .params
            .insert(param::CONTEXT.to_string(), target.name.clone());
    }
    if let Some(exec) = &target.spec.auth.exec {
        add_relogin(&mut failure, Some(&Relogin::of(exec, env)));
        if matches!(error, AuthError::PluginNotFound { .. }) {
            failure.install_hint = exec.install_hint.as_deref().map(|hint| {
                let safe = kd_api::text::display_safe(hint);
                safe.chars().take(MAX_INSTALL_HINT).collect()
            });
        }
    }
    failure.stderr_tail = stderr_tail;
    failure
}

/// The failure banner of a SelfSubjectReview error that stops the attempt. A credential
/// error (the auth layer ran the plugin again after a 401 and it failed) gets the banner
/// of [`auth_failure`], with the stderr of that run: the same one the progress follower
/// sends, whichever arrives last. Otherwise the code with the server of a network
/// failure, and the context when the text names it (a 401 to fresh credentials).
pub(super) fn identity_failure(
    target: &Target,
    env: &ResolvedEnv,
    source: &dyn CredentialSource,
    error: &IdentityError,
) -> ConnectionFailure {
    if let IdentityError::Transport(TransportError::Credentials(error)) = error {
        return auth_failure(target, env, error, failed_stderr_tail(source, error));
    }
    let code = error.code();
    let mut failure = failure_of(error);
    add_server(&mut failure, code, target);
    if takes_context(code) {
        failure
            .params
            .insert(param::CONTEXT.to_string(), target.name.clone());
    }
    failure
}

/// The stderr tail of `error`, just returned by `source`: a source publishes `Failed`,
/// with the stderr of the run that failed, before it returns the error, so the tail is
/// there whether or not the progress follower ran meanwhile. Empty when the progress is
/// no longer this failure (a newer run started).
pub(super) fn failed_stderr_tail(source: &dyn CredentialSource, error: &AuthError) -> Vec<String> {
    match &*source.progress().borrow() {
        AuthProgress::Failed {
            code,
            params,
            stderr_tail,
        } if *code == error.code() && *params == error.params() => stderr_tail.clone(),
        _ => Vec::new(),
    }
}

/// The longest wait for the release of the ESO controller.
const ESO_RELEASE_DEADLINE: Duration = Duration::from_secs(15);

/// What the diagnostic report says of the ESO API.
fn eso_state(eso: &EsoApi) -> kd_api::connection::EsoApiState {
    use kd_api::connection::EsoApiState;
    match eso {
        EsoApi::Served { version } => EsoApiState::Served {
            version: version.clone(),
        },
        EsoApi::Absent => EsoApiState::Absent,
        EsoApi::Unsupported { version } => EsoApiState::Unsupported {
            version: version.clone(),
        },
        EsoApi::Unknown => EsoApiState::Unknown,
    }
}

/// The ESO version served, for the YAML of ESO objects.
fn eso_version(eso: &EsoApi) -> Option<String> {
    match eso {
        EsoApi::Served { version } => Some(version.clone()),
        EsoApi::Unknown => Some("v1".to_string()),
        EsoApi::Absent | EsoApi::Unsupported { .. } => None,
    }
}

/// Reads the environment of exec plugins: the login shell (at most its timeout) or the
/// given variables. Also returns how the `PATH` was read, for `auth.plugin_not_found`
/// ("PATH lu via zsh -il (0,4 s)").
pub(crate) async fn read_plugin_env(env: &PluginEnv) -> (ResolvedEnv, Option<String>) {
    let command = match env {
        PluginEnv::Fixed(variables) => return (ResolvedEnv::from_pairs(variables.clone()), None),
        PluginEnv::LoginShell(command) => command,
    };
    let request = LoginEnvRequest {
        shell: command.shell.clone(),
        app_binary: command.app_binary.clone(),
        timeout: command.timeout,
    };
    let shell = command
        .shell
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| String::from("sh"));
    let started = Instant::now();
    let result = read_login_env(&request).await;
    let seconds = started.elapsed().as_secs_f64();
    match result {
        Ok(env) => (env, Some(format!("{shell} -il ({seconds:.1} s)"))),
        Err(error) => {
            tracing::warn!(error = %error, "login shell environment not read");
            let note = match error {
                kd_core::auth::LoginEnvError::Timeout { seconds } => {
                    format!("{shell} -il (no answer in {seconds} s)")
                }
                _ => format!("{shell} -il (failed)"),
            };
            (ResolvedEnv::empty(), Some(note))
        }
    }
}

/// The re-login command of a context: its line, and whether it is the login command of
/// a CLI the host knows (aws, gcloud, az), which "Lancer dans un terminal" may open.
#[derive(Debug, Clone)]
struct Relogin {
    /// [`relogin_command`].
    line: String,
    /// [`login_command`] knows it.
    known: bool,
}

impl Relogin {
    fn of(exec: &ExecSpec, env: &ResolvedEnv) -> Relogin {
        Relogin {
            line: relogin_command(exec, env),
            known: login_command(exec, env).is_some(),
        }
    }
}

/// Codes of a failure that shows the re-login command: expired credentials, a plugin
/// that needs a terminal, a plugin that timed out.
fn offers_relogin(code: Code) -> bool {
    matches!(
        code,
        Code::AuthCredentialsExpired | Code::AuthPluginNeedsTty | Code::AuthPluginTimeout
    )
}

/// Adds the re-login command to a failure that offers one, and "Lancer dans un
/// terminal" when it is a login command the host knows.
fn add_relogin(failure: &mut ConnectionFailure, relogin: Option<&Relogin>) {
    if let (true, Some(relogin)) = (offers_relogin(failure.code), relogin) {
        failure.relogin_command = Some(relogin.line.clone());
        failure.login_in_terminal = relogin.known;
        failure
            .params
            .insert(param::COMMAND.to_string(), relogin.line.clone());
    }
}

/// Appends the folder `path` of "Ajouter un dossier…" to `extra_path`, after every
/// folder searched already: `Some(true)` when added, `Some(false)` when listed already,
/// `None` (a debug log line, nothing changes) when it is not an absolute path of an
/// existing folder that a `PATH` can hold ([`crate::live::is_plugin_folder`]).
fn add_plugin_folder(extra_path: &mut Vec<PathBuf>, path: &str) -> Option<bool> {
    let folder = PathBuf::from(path);
    if !crate::live::is_plugin_folder(&folder) {
        tracing::debug!("plugin folder refused: not an existing folder a PATH can hold");
        return None;
    }
    if extra_path.contains(&folder) {
        return Some(false);
    }
    extra_path.push(folder);
    tracing::info!(folders = extra_path.len(), "plugin folder added");
    Some(true)
}

/// "Lancer dans un terminal" while no failure is on screen (the host connects, asks
/// for an approval or reads the environment): nothing runs.
fn refuse_login_in_terminal() {
    tracing::debug!("login in a terminal refused: no failure on screen");
}

/// Adds the server of the context to a network failure.
fn add_server(failure: &mut ConnectionFailure, code: Code, target: &Target) {
    if matches!(
        code,
        Code::WatchUnreachable | Code::AuthTlsFailed | Code::WatchProxyFailed
    ) {
        failure.params.insert(
            param::SERVER.to_string(),
            target.spec.target.server_for_display(),
        );
    }
}

/// Codes of a failure that says nothing of the user nor of the rights, of a watch
/// (`watch.error`) or of a request (`read.failed`): the next attempt may work.
pub(super) fn is_network_code(code: Code) -> bool {
    matches!(
        code,
        Code::WatchUnreachable
            | Code::WatchProxyFailed
            | Code::AuthTlsFailed
            | Code::WatchError
            | Code::ReadFailed
    )
}

/// Codes whose catalog text names the context.
fn takes_context(code: Code) -> bool {
    matches!(
        code,
        Code::AuthCredentialsExpired
            | Code::AuthOidcUnsupported
            | Code::AuthProviderUnsupported
            | Code::AuthUnauthorized
            | Code::AuthContextNotFound
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
    use kd_core::live::{
        AuthSpec, BoxFuture, ClusterTarget, ContextSpec, Credentials, ExecEnvVar,
        ExecInteractiveMode, ExecSpec,
    };
    use secrecy::SecretString;

    use super::*;

    /// What the `aws` plugin prints when the SSO session expired.
    const PLUGIN_STDERR: &str =
        "Error when retrieving token from sso: Token has expired and refresh failed";

    /// The context of the `aws` plugin.
    const CONTEXT: &str = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";

    fn plugin_stderr() -> Vec<String> {
        vec![PLUGIN_STDERR.to_string()]
    }

    /// A source whose plugin prints its stderr and exits at once: `Connecting` with the
    /// stderr, then `Failed`, both sent in one go before `current` returns.
    struct QuickFailure {
        progress: watch::Sender<AuthProgress>,
    }

    impl QuickFailure {
        fn new() -> Self {
            QuickFailure {
                progress: watch::channel(AuthProgress::Idle).0,
            }
        }

        /// One run that prints its stderr and fails, without yielding.
        fn fail_at_once(&self) -> AuthError {
            let error = AuthError::CredentialsExpired {
                plugin: Some("aws".to_string()),
            };
            self.progress.send_replace(AuthProgress::Connecting {
                plugin: Some("aws".to_string()),
                started_at: 0,
                stderr_tail: plugin_stderr(),
            });
            self.progress.send_replace(AuthProgress::Failed {
                code: error.code(),
                params: error.params(),
                stderr_tail: plugin_stderr(),
            });
            error
        }
    }

    impl CredentialSource for QuickFailure {
        fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
            let error = self.fail_at_once();
            Box::pin(async move { Err(error) })
        }

        fn refresh(&self, _reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
            self.current()
        }

        fn cancel(&self) {}

        fn progress(&self) -> watch::Receiver<AuthProgress> {
            self.progress.subscribe()
        }
    }

    /// The `aws` context of the testkit (`AWS_PROFILE=dev`).
    fn aws_target() -> Target {
        let spec = ContextSpec {
            context_name: CONTEXT.to_string(),
            cluster_name: "eks-payments".to_string(),
            user_name: "aws-user".to_string(),
            namespace: Some("payments".to_string()),
            target: ClusterTarget::new("https://payments.eks.test"),
            auth: AuthSpec {
                exec: Some(ExecSpec {
                    api_version: "client.authentication.k8s.io/v1".to_string(),
                    command: "aws".to_string(),
                    args: vec![SecretString::from("eks")],
                    env: vec![ExecEnvVar {
                        name: "AWS_PROFILE".to_string(),
                        value: SecretString::from("dev"),
                    }],
                    interactive_mode: ExecInteractiveMode::Never,
                    provide_cluster_info: false,
                    install_hint: None,
                }),
                ..AuthSpec::anonymous()
            },
            user_file: PathBuf::from("/kubeconfig-never-read"),
            kubeconfig_files: Vec::new(),
        };
        Target {
            name: CONTEXT.to_string(),
            spec,
            tag: None,
            kubeconfig_files: Vec::new(),
        }
    }

    /// Follows `source` the way `Io::follow_progress` does for `target`.
    fn follow(
        source: &dyn CredentialSource,
        target: &Target,
    ) -> crossbeam_channel::Receiver<EngineInput> {
        let (inputs, engine) = crossbeam_channel::unbounded();
        let relogin = target
            .spec
            .auth
            .exec
            .as_ref()
            .map(|exec| Relogin::of(exec, &ResolvedEnv::empty()));
        spawn_progress_follower(source.progress(), inputs, target.name.clone(), relogin);
        engine
    }

    /// The next connection state the follower sends (the test yields to it meanwhile).
    async fn next_state(engine: &crossbeam_channel::Receiver<EngineInput>) -> ConnectionState {
        let wait = async {
            loop {
                match engine.try_recv() {
                    Ok(EngineInput::Connection(ConnectionUpdate::State(state))) => return state,
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(Duration::from_millis(1)).await,
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .expect("the follower sends a state")
    }

    /// The race of 2026-11-26: the plugin printed and failed before the follower read
    /// the watch, which then held `Failed` only. The banner still shows the stderr.
    #[tokio::test]
    async fn the_follower_shows_the_stderr_of_a_failure_it_saw_alone() {
        let source = QuickFailure::new();
        let target = aws_target();
        let engine = follow(&source, &target);
        // No await between the spawn and the failure: on this current-thread runtime the
        // follower has not run yet, so it never sees `Connecting`.
        let error = source.fail_at_once();
        let ConnectionState::Failed { failure } = next_state(&engine).await else {
            panic!("not a failure");
        };
        assert_eq!(failure.code, error.code());
        assert_eq!(
            failure.stderr_tail,
            plugin_stderr(),
            "the plugin stderr is kept"
        );
        assert_eq!(
            failure.relogin_command.as_deref(),
            Some("aws sso login --profile dev")
        );
        assert!(failure.login_in_terminal, "aws has a known login command");
        assert_eq!(
            failure.params.get(param::CONTEXT).map(String::as_str),
            Some(CONTEXT)
        );
        // The race did happen: the follower sent the failure and nothing before it.
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(engine.try_recv().is_err(), "the follower saw only `Failed`");
    }

    /// A renewed session is connected again once the server said whose the credentials are:
    /// a server that does not answer is asked again, and another user is never said to be
    /// connected in the session of the first.
    #[tokio::test]
    async fn a_renewed_session_goes_on_only_as_the_same_user() {
        let review = RouteMatch::post("/apis/authentication.k8s.io/v1/selfsubjectreviews");
        let signed_in = |user: &str| {
            let body = format!(r#"{{"status":{{"userInfo":{{"username":"{user}"}}}}}}"#);
            FakeResponse::json(201, &body)
        };
        let server = FakeApiServer::new();
        let unreachable = TransportError::Timeout {
            server: "payments.eks.test".to_string(),
        };
        server.on(review.clone(), FakeResponse::fail(unreachable));
        server.on(review.clone(), FakeResponse::status(429));
        server.on(review.clone(), FakeResponse::status(500));
        server.on(review.clone(), signed_in("jane"));
        server.always(review, signed_in("bob"));
        let (renewals, progress) = watch::channel(AuthProgress::Idle);
        let (inputs, engine) = crossbeam_channel::unbounded();
        let another_user = tokio::spawn(renewed_as_another(
            progress,
            Arc::new(server.clone()),
            Some(ConfirmedIdentity::new("jane", [])),
            inputs,
            Duration::from_millis(1),
        ));

        renewals.send_replace(AuthProgress::Idle);
        assert_eq!(next_state(&engine).await, ConnectionState::Connected);
        assert_eq!(server.requests().len(), 4, "asked until it answered");
        assert!(!another_user.is_finished());

        renewals.send_replace(AuthProgress::Idle);
        tokio::time::timeout(Duration::from_secs(10), another_user)
            .await
            .expect("the session of jane ends")
            .expect("no panic");
        assert!(engine.try_recv().is_err(), "nothing said for bob");
    }

    /// A plugin whose tokens are over as soon as they are given: it runs again at each
    /// request, the first [`ShortLived::RUNS`] ones.
    struct ShortLived {
        progress: watch::Sender<AuthProgress>,
        runs: AtomicUsize,
    }

    impl ShortLived {
        const RUNS: usize = 20;
    }

    impl CredentialSource for ShortLived {
        fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
            if self.runs.fetch_add(1, Ordering::Relaxed) < Self::RUNS {
                self.progress.send_replace(AuthProgress::Idle);
            }
            Box::pin(async { Ok(Credentials::anonymous()) })
        }

        fn refresh(&self, _reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
            self.current()
        }

        fn cancel(&self) {}

        fn progress(&self) -> watch::Receiver<AuthProgress> {
            self.progress.subscribe()
        }
    }

    /// The review itself can run the login plugin: the next one waits, or the plugin would
    /// run without end.
    #[tokio::test]
    async fn a_review_that_renews_the_credentials_is_not_sent_again_at_once() {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::post("/apis/authentication.k8s.io/v1/selfsubjectreviews"),
            FakeResponse::json(201, r#"{"status":{"userInfo":{"username":"jane"}}}"#),
        );
        let source = Arc::new(ShortLived {
            progress: watch::channel(AuthProgress::Idle).0,
            runs: AtomicUsize::new(0),
        });
        let (inputs, _engine) = crossbeam_channel::unbounded();
        let another_user = renewed_as_another(
            source.progress(),
            Arc::new(AuthorizedTransport::new(
                Arc::new(server.clone()),
                source.clone(),
            )),
            Some(ConfirmedIdentity::new("jane", [])),
            inputs,
            Duration::from_secs(3_600),
        );
        source.progress.send_replace(AuthProgress::Idle);
        tokio::time::timeout(Duration::from_millis(100), another_user)
            .await
            .expect_err("it goes on with the session");
        assert_eq!(server.requests().len(), 1);
    }

    /// The banner built from the error `current` returned has the stderr before the
    /// follower ran, and the follower's banner is the same one.
    #[tokio::test]
    async fn the_failure_returned_by_the_source_keeps_its_stderr() {
        let source: Arc<dyn CredentialSource> = Arc::new(QuickFailure::new());
        let target = aws_target();
        let env = ResolvedEnv::empty();
        let engine = follow(&*source, &target);
        let error = source.current().await.expect_err("the plugin fails");
        assert!(engine.try_recv().is_err(), "the follower has not run yet");
        let failure = auth_failure(&target, &env, &error, failed_stderr_tail(&*source, &error));
        assert_eq!(failure.code, Code::AuthCredentialsExpired);
        assert_eq!(
            failure.stderr_tail,
            plugin_stderr(),
            "the plugin stderr is kept"
        );
        assert_eq!(
            failure.relogin_command.as_deref(),
            Some("aws sso login --profile dev")
        );
        let ConnectionState::Failed { failure: followed } = next_state(&engine).await else {
            panic!("not a failure");
        };
        assert_eq!(followed, failure, "both banners are the same");
    }

    /// A failure shows the stderr of its own run only: not the lines of another failure,
    /// not those of a newer run.
    #[test]
    fn a_failure_never_takes_the_stderr_of_another_run() {
        let source = QuickFailure::new();
        let error = source.fail_at_once();
        assert_eq!(failed_stderr_tail(&source, &error), plugin_stderr());
        let other = AuthError::PluginFailed {
            plugin: "aws".to_string(),
            exit_code: Some(1),
        };
        assert!(failed_stderr_tail(&source, &other).is_empty());
        source.progress.send_replace(AuthProgress::Connecting {
            plugin: Some("aws".to_string()),
            started_at: 1,
            stderr_tail: vec!["a newer run".to_string()],
        });
        assert!(failed_stderr_tail(&source, &error).is_empty());
        // No run, no stderr: the banner of an error that comes with no run.
        let target = aws_target();
        let not_found = AuthError::PluginNotFound {
            plugin: "aws".to_string(),
            path_source: None,
        };
        let failure = auth_failure(&target, &ResolvedEnv::empty(), &not_found, Vec::new());
        assert!(failure.stderr_tail.is_empty());
        // A plugin not found shows no re-login command, so no terminal either.
        assert!(failure.relogin_command.is_none());
        assert!(!failure.login_in_terminal);
    }

    /// Only the codes that show the re-login command offer "Lancer dans un terminal",
    /// and only for a login command the host knows.
    #[test]
    fn only_a_known_login_command_offers_a_terminal() {
        let target = aws_target();
        let exec = target.spec.auth.exec.as_ref().expect("an exec context");
        let known = Relogin::of(exec, &ResolvedEnv::empty());
        let mut unknown_exec = exec.clone();
        unknown_exec.command = "/opt/tsh".to_string();
        let unknown = Relogin::of(&unknown_exec, &ResolvedEnv::empty());
        assert_eq!(unknown.line, "tsh");
        for code in [
            Code::AuthCredentialsExpired,
            Code::AuthPluginNeedsTty,
            Code::AuthPluginTimeout,
        ] {
            let mut failure = failure_code(code);
            add_relogin(&mut failure, Some(&known));
            assert!(failure.login_in_terminal, "{code}");
            assert_eq!(
                failure.relogin_command.as_deref(),
                Some("aws sso login --profile dev")
            );
            let mut failure = failure_code(code);
            add_relogin(&mut failure, Some(&unknown));
            assert!(!failure.login_in_terminal, "{code}");
            assert_eq!(failure.relogin_command.as_deref(), Some("tsh"));
        }
        for code in [
            Code::AuthPluginNotFound,
            Code::AuthPluginFailed,
            Code::WatchUnreachable,
        ] {
            let mut failure = failure_code(code);
            add_relogin(&mut failure, Some(&known));
            assert!(!failure.login_in_terminal, "{code}");
            assert!(failure.relogin_command.is_none(), "{code}");
        }
    }

    /// "Ajouter un dossier…" on the host: only an absolute path of an existing folder is
    /// searched, after every folder searched already, and only once.
    // `:` is the `PATH` separator of Unix, and no name of a file on Windows.
    #[cfg(unix)]
    #[test]
    fn a_plugin_folder_is_appended_once_and_only_when_it_is_a_folder() {
        let dir = tempfile::tempdir().expect("temp folder");
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        std::fs::create_dir_all(&first).expect("first folder");
        std::fs::create_dir_all(&second).expect("second folder");
        let file = dir.path().join("a-file");
        std::fs::write(&file, "not a folder").expect("file");
        // A folder whose name holds the `PATH` separator.
        let colon = dir.path().join("a:b");
        std::fs::create_dir_all(&colon).expect("odd folder");
        let mut extra_path = vec![first.clone()];
        let text = |path: &std::path::Path| path.display().to_string();

        assert_eq!(
            add_plugin_folder(&mut extra_path, &text(&second)),
            Some(true)
        );
        assert_eq!(extra_path, vec![first.clone(), second.clone()]);
        assert_eq!(
            add_plugin_folder(&mut extra_path, &text(&second)),
            Some(false)
        );
        assert_eq!(
            add_plugin_folder(&mut extra_path, &text(&first)),
            Some(false)
        );
        for refused in [
            text(&file),
            text(&dir.path().join("missing")),
            "relative/folder".to_string(),
            String::new(),
            text(&colon),
        ] {
            assert_eq!(
                add_plugin_folder(&mut extra_path, &refused),
                None,
                "{refused}"
            );
        }
        assert_eq!(extra_path, vec![first, second], "the order never changes");
    }
}
