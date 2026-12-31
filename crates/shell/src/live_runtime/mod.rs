//! The live host behind [`crate::live::LiveHost`]: two threads and the messages between
//! them. Private: this is where kd-core's live modules are wired.
//!
//! ```text
//!   UI ── HostCommand ──>  kd-engine thread  <── EngineInput ── kd-io thread (tokio)
//!   UI <── views, events ─┘   (Engine, status)  ── IoCommand ──>  (kubeconfig, env,
//!                                                                 auth, identity,
//!                                                                 watches)
//! ```
//!
//! - `kd-engine` owns the [`Engine`] and the [`HostStatus`]; it applies the deltas of
//!   the watches in arrival order, ticks the engine, forwards the connection changes
//!   to the UI and tells the I/O side which namespaces need Secret watches.
//! - `kd-io` runs a current-thread tokio runtime that does I/O only: the login-shell
//!   environment, the exec plugin, SelfSubjectReview, discovery, the watches, the
//!   periodic readings of the overview (`overview_io`), the
//!   YAML requests and log streams of the detail view (`detail_io`), and the questions
//!   of the assistant (`assistant_io`). A
//!   watch event becomes a [`Delta`] with a local sequence number and the reception
//!   time, never ordered by `resourceVersion`.
//!
//! Both threads stop on [`HostCommand::Shutdown`](crate::host::HostCommand::Shutdown);
//! dropping the tokio runtime drops the watches (their connections close) and the exec
//! credential source (its plugin is killed with its process group).

mod access_io;
mod application_io;
mod applications_io;
mod approvals;
mod argo_runs_io;
mod assistant_io;
pub(crate) mod clusters_io;
mod compare_io;
mod debug_io;
pub(crate) mod delete_target;
mod deletion_io;
mod detail_io;
mod discovery;
pub(crate) mod edit_target;
mod engine_loop;
mod eso_release;
mod eviction;
mod files_io;
#[cfg(all(test, unix))]
mod files_tests;
mod forward_io;
pub(crate) mod group_target;
mod held_index;
#[cfg(all(test, unix))]
mod helm_change_tests;
mod helm_io;
mod incident_io;
mod io;
mod kinds_io;
mod talk_io;
#[cfg(any(all(test, unix), feature = "testkit"))]
pub(crate) use self::eso_release::serve_eso_release;
#[cfg(feature = "testkit")]
pub(crate) use self::kinds_io::serve_discovery;
#[cfg(feature = "testkit")]
pub(crate) use self::kinds_io::serve_namespaces;
mod overview_io;
pub(crate) use self::overview_io::can_i_list_all_namespaces;
#[cfg(feature = "testkit")]
pub(crate) use self::overview_io::serve_overview_probes;
mod compliance_io;
mod create_io;
pub(crate) mod create_target;
mod cut;
mod layout;
pub(crate) mod login_kubeconfig;
mod news;
mod operator_io;
pub(crate) mod operator_target;
pub(crate) mod policy_io;
mod protected_io;
mod reach_io;
mod rollout_io;
mod scaling_io;
mod scans_io;
mod second_cluster;
mod secret_values_io;
mod setup;
mod shells_io;
mod sizing_io;
mod store_check;
mod upgrade_io;
mod usage_history_io;
pub(crate) mod version_io;
mod volume_usage_io;
mod watches;
pub(crate) mod write_target;

// The exec plugins and the kubectl of these tests are `/bin/sh` scripts.
#[cfg(all(test, unix))]
mod access_tests;
#[cfg(all(test, unix))]
mod application_tests;
#[cfg(all(test, unix))]
mod argo_runs_tests;
#[cfg(all(test, unix))]
mod assistant_tests;
#[cfg(all(test, unix))]
mod changes_tests;
#[cfg(all(test, unix))]
mod clusters_tests;
#[cfg(all(test, unix))]
mod compare_tests;
#[cfg(all(test, unix))]
mod compliance_tests;
#[cfg(all(test, unix))]
mod create_tests;
#[cfg(all(test, unix))]
mod debug_tests;
#[cfg(all(test, unix))]
mod deletion_tests;
#[cfg(all(test, unix))]
mod detail_follow_tests;
#[cfg(all(test, unix))]
mod detail_tests;
#[cfg(all(test, unix))]
mod fleet_tests;
#[cfg(all(test, unix))]
mod helm_tests;
#[cfg(all(test, unix))]
mod incident_tests;
#[cfg(all(test, unix))]
mod launch_tests;
#[cfg(all(test, unix))]
mod login_tests;
#[cfg(all(test, unix))]
mod operator_tests;
#[cfg(all(test, unix))]
mod plugin_folder_tests;
#[cfg(all(test, unix))]
mod protected_tests;
#[cfg(all(test, unix))]
mod reach_tests;
#[cfg(all(test, unix))]
mod rollout_tests;
#[cfg(all(test, unix))]
mod scaling_tests;
#[cfg(all(test, unix))]
mod scans_tests;
#[cfg(all(test, unix))]
mod secret_values_tests;
#[cfg(all(test, unix))]
mod shell_tests;
#[cfg(all(test, unix))]
mod sizing_tests;
#[cfg(all(test, unix))]
mod talk_tests;
#[cfg(all(test, unix))]
mod tests;
#[cfg(all(test, unix))]
mod upgrade_tests;
#[cfg(all(test, unix))]
mod usage_history_tests;
#[cfg(all(test, unix))]
mod volume_usage_tests;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crossbeam_channel::unbounded;
use kd_api::connection::{AccessLimit, ConnectionState, IdentityStatus, PluginApprovalRequest};
use kd_api::{Code, ConnectionCommand, Params};
use kd_core::engine::{Engine, EngineChannels, EngineConfig, WarningList};
use kd_core::live::ApiTransport;
use kd_core::model::Delta;
use tokio::sync::mpsc;

use crate::clock::system_now;
use crate::host::{CommandSender, EventReceiver, HostError, HostStatus, Waker};
use crate::live::{ContextList, Joinable, LiveConfig, LiveHost};

/// Where the API requests go.
#[derive(Clone)]
pub(crate) enum Backend {
    /// The hyper + rustls transport to the server of the context.
    Network,
    /// An in-process API server (tests): the auth layer of the real transport runs over
    /// it, so the credential path is the real one.
    #[cfg_attr(not(any(test, feature = "testkit")), allow(dead_code))]
    InProcess(Arc<dyn ApiTransport>),
}

/// What the I/O side sends to the engine thread, in order.
pub(crate) enum EngineInput {
    /// What the network left of the reading of a page.
    Cut(Box<EngineInput>),
    /// One watch event, as an engine delta.
    Delta(Delta),
    /// The watch of this scope starts. Its first word may be long to come.
    Watched(kd_api::Scope),
    /// What became of the list of the Warning Events of the whole cluster, which has no list
    /// semantics (see `Engine::note_warnings`).
    Warnings(WarningList),
    /// A watch left the plan and was stopped: the engine forgets its scope (see
    /// `Engine::unwatch`). For a per-namespace one, its namespace is no longer of interest or
    /// its kind left its per-namespace fallback; for a cluster-wide one, the cluster does not
    /// have the kind.
    Unwatched {
        /// The scope of the stopped watch.
        scope: kd_api::Scope,
        /// The cluster-wide scope of the kind covers nothing, though it may read live:
        /// Events while the Warning Event watch is refused (the ESO Event list makes
        /// their scope live). The engine sees every other refusal in its own scopes.
        refused_cluster_wide: bool,
    },
    /// The connection changed.
    Connection(ConnectionUpdate),
    /// Replace the engine with one on this store (another partition or sub-partition);
    /// `None` runs in memory only. Sent before any watch starts.
    Rebuild {
        /// The store file.
        store: Option<PathBuf>,
    },
    /// A notice for the banner or the sidebar foot (ESO absent, unsupported version).
    Notice {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// What a YAML request or a log stream of the detail view read.
    Detail(crate::detail::DetailInput),
    /// What discovery, a table or a detail of the generic browser read.
    Kinds(crate::kinds::KindInput),
    /// The Events of the object of the open detail, as the engine asked for them.
    DetailEvents {
        /// What it asked.
        ask: kd_core::engine::EventsAsk,
        /// What was read.
        read: kd_core::resources::ObjectEvents,
    },
    /// The environment of the session was read: whether kubectl is on its PATH, and
    /// how the PATH was read (for exec).
    ExecReady {
        /// kubectl was found.
        kubectl_found: bool,
        /// `zsh -il (0.4 s)`.
        path_source: Option<String>,
    },
    /// What an exec or a delete gave.
    Protected(crate::protected::ProtectedInput),
    /// What the read of the values of a Secret gave ("Afficher les valeurs").
    SecretValues(crate::secret_values::SecretValuesInput),
    /// What the read of the content of a Helm release gave ("Afficher le contenu").
    ReleaseContent(crate::helm_content::ReleaseInput),
    /// What the read of the versions of a Deployment gave.
    Rollout(crate::rollout::RolloutInput),
    /// What the read of the analyses of a Rollout of Argo Rollouts gave.
    ArgoRuns(crate::argo_runs::ArgoRunsInput),
    /// What the read of the way of a request gave.
    Reach(crate::reach::ReachInput),
    /// What the read of what keeps an object being deleted gave.
    Deletion(crate::deletion::DeletionInput),
    /// What the reads of the road of a scale-up gave.
    Scaling(crate::scaling::ScalingInput),
    /// What the Prometheus of the cluster gave, or the Services that look like one.
    UsageHistory(crate::usage_history::UsageHistoryInput),
    /// How full the volumes of the claims are, as the Prometheus of the cluster kept it.
    VolumeUsage(crate::volume_usage::VolumeUsageInput),
    /// The volumes nearly full, for the issue list.
    VolumeWatch(crate::volume_watch::VolumeWatchInput),
    /// The roles and the bindings of the cluster, as far as they could be read.
    Access(crate::access::AccessInput),
    /// What was read for the page of who can talk to whom.
    Talk(crate::talk::TalkInput),
    /// What the workloads used over 7 days, or the workload of the unfolded row.
    Sizing(crate::sizing::SizingInput),
    /// A part of what is read for the page of the upgrade.
    Upgrade(crate::upgrade::UpgradeInput),
    /// The reports of the scanners and of the policy engines.
    Scans(crate::scans::ScansInput),
    /// What the reads of the rules answered.
    Compliance(crate::compliance::ComplianceInput),
    /// A step of the reading of the page that compares two sides.
    Compare(crate::compare::CompareInput),
    /// The log of the incident report.
    Incident(crate::incident_host::IncidentInput),
    /// What a periodic reading of the overview gave.
    Overview(kd_core::overview::ProbeOutcome),
    /// What the read of an Application that moved gave (what changed).
    Application {
        /// The Application.
        key: kd_api::ObjectKey,
        /// Its syncs, or why it could not be read.
        result: Result<kd_core::changes::ApplicationHistory, Code>,
    },
    /// What a reading of metrics-server gave.
    Usage(kd_core::usage::UsageReading),
    /// What the read of a port-forward object or a running forward gave.
    PortForward(crate::port_forward::ForwardInput),
    /// What a question or the test of the assistant gave, and its questions about what
    /// the engine holds.
    Assistant(crate::assistant_host::AssistantInput),
}

/// The news of one log stream (its number and what happened), from the log task of the
/// I/O side to the engine thread.
pub(crate) type StreamNews = (u64, crate::detail::StreamUpdate);

/// Log stream news that may wait for the engine thread. The channel is bounded: while
/// it is full the log task waits (the HTTP stream is not read meanwhile), so a busy
/// engine thread (a 50 000 Pod list) never lets log lines pile up.
pub(crate) const STREAM_NEWS_IN_FLIGHT: usize = 8;

/// One change of the connection status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConnectionUpdate {
    /// The context in use: what is confirmed runs in it.
    Context {
        /// Its full name.
        name: String,
        /// The kubeconfig files it was read from.
        kubeconfig_files: Vec<PathBuf>,
    },
    /// The namespace the context names: where an object that names none is created.
    Namespace(Option<String>),
    /// The state (also sent to the UI as an event).
    State(ConnectionState),
    /// An approval to ask (also sent as an event), or none pending any more.
    Approval(Option<PluginApprovalRequest>),
    /// The identity status (also sent as an event).
    Identity(IdentityStatus),
    /// A limit of one kind (also sent as an event); it replaces an earlier limit of
    /// the same kind and reason.
    Limit(AccessLimit),
    /// The limit of this sort of one kind is withdrawn: the kind is read cluster-wide
    /// again, or its namespaces fit under the cap (status only; the UI reads the limits
    /// from the status).
    Unlimited(kd_api::Kind, watches::LimitSort),
    /// The server version.
    ServerVersion(String),
    /// The External Secrets API found by discovery.
    EsoApi(kd_api::connection::EsoApiState),
    /// The release of the ESO controller.
    EsoRelease(kd_api::connection::EsoRelease),
    /// Whether TLS verification is disabled for the context.
    TlsVerificationDisabled(bool),
    /// What "Lancer dans un terminal" gave (sent as an event only).
    LoginInTerminal(kd_api::connection::LoginTerminalOutcome),
}

/// The namespaces the watches need beyond the cluster-wide ones.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Interest {
    /// The namespaces whose Secrets and ConfigMaps must be watched (those holding
    /// ExternalSecrets, the namespace of the selected Pod and of the chain start); also
    /// watched for a kind whose cluster-wide watch is refused, within the cap.
    pub(crate) namespaces: BTreeSet<String>,
    /// The namespaces picked for every list (the namespace token): watched first, after
    /// the context namespace, for a kind whose cluster-wide watch is refused (within
    /// the cap). Their Secrets are not watched for this.
    pub(crate) picked: BTreeSet<String>,
}

/// What the engine thread sends to the I/O side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IoCommand {
    /// An answer of the UI.
    Connection(ConnectionCommand),
    /// The namespaces the watches need ([`Interest`]).
    Interest(Interest),
    /// The system woke up or the wall clock jumped: restart every watch.
    RestartWatches,
    /// A YAML request or a log stream of the detail view to start or cancel.
    Detail(crate::detail::DetailAction),
    /// A table, a detail or a YAML request of the generic browser.
    Kinds(crate::kinds::KindAction),
    /// A confirmed protected action (exec, delete) to run.
    Protected(Box<crate::protected::ProtectedTask>),
    /// The values of a Secret to read, or the read in flight to forget.
    SecretValues(crate::secret_values::SecretValuesTask),
    /// The versions of a Deployment to read, or the read in flight to forget (dropped
    /// outside a session: they are asked again once connected).
    Rollout(crate::rollout::RolloutTask),
    /// The analyses of a Rollout of Argo Rollouts to read, or the read in flight to forget
    /// (dropped outside a session too).
    ArgoRuns(crate::argo_runs::ArgoRunsTask),
    /// The way of a request to read, its workloads, or the read in flight to forget (dropped
    /// outside a session too).
    Reach(crate::reach::ReachTask),
    /// What keeps an object being deleted to read, or the read in flight to forget (dropped
    /// outside a session too).
    Deletion(crate::deletion::DeletionTask),
    /// The road of a scale-up to read, the room for a Pod, or the read in flight to forget
    /// (dropped outside a session too).
    Scaling(crate::scaling::ScalingTask),
    /// The past of an object to read from the Prometheus of the cluster, the read in flight to
    /// forget, or the Services to search (dropped outside a session too).
    UsageHistory(crate::usage_history::UsageHistoryTask),
    /// How full the volumes of the claims are, to read or to forget (dropped outside a session
    /// too).
    VolumeUsage(crate::volume_usage::VolumeUsageTask),
    /// The volumes nearly full, to read or to forget (dropped outside a session too).
    VolumeWatch(crate::volume_watch::VolumeWatchTask),
    /// The roles and the bindings to read, or the reading in flight to forget (dropped
    /// outside a session too).
    Access(crate::access::AccessTask),
    /// Read for the page of who can talk to whom.
    Talk(crate::talk::TalkTask),
    /// What the workloads used over 7 days to read, or the workload of the unfolded row, or the
    /// readings in flight to forget (dropped outside a session too).
    Sizing(crate::sizing::SizingTask),
    /// What to read for the page of the upgrade, or to stop reading (dropped outside a
    /// session too).
    Upgrade(crate::upgrade::UpgradeTask),
    /// The reports of the scanners and of the policy engines to read, or to stop reading
    /// (dropped outside a session too).
    Scans(crate::scans::ScansTask),
    /// A read of the rules, or its end.
    Compliance(crate::compliance::ComplianceTask),
    /// What to read for the page that compares two sides, an approval, or to stop (dropped
    /// outside a session too).
    Compare(crate::compare::CompareTask),
    /// The log to read for the incident report, or to stop.
    Incident(crate::incident_host::IncidentTask),
    /// The Applications that moved, to read once each (dropped outside a session: they are
    /// named again after the next reading).
    Applications(Vec<kd_api::ObjectKey>),
    /// The read of a port-forward object, a forward to start or one to stop.
    PortForward(crate::port_forward::ForwardTask),
    /// Stop.
    Shutdown,
}

/// The connected session the actions of the user run in (a delete, a port-forward, the
/// values of a Secret), while it runs.
#[derive(Clone)]
pub(super) struct ClusterSession {
    /// The transport of the session.
    pub(super) transport: Arc<dyn ApiTransport>,
    /// The context (for the `kubectl auth can-i` commands).
    pub(super) context: String,
    /// The confirmed user, if any (for the 403 messages).
    pub(super) user: Option<String>,
}

/// The two threads of a running live host.
pub(crate) struct Threads {
    engine: Joinable,
    io: Joinable,
    io_commands: mpsc::UnboundedSender<IoCommand>,
    /// Set by each thread while it unwinds from a panic.
    panicked: Arc<Panicked>,
}

/// Which threads panicked. Only a panic sets a flag: a thread that returns (the I/O
/// thread does when its runtime cannot start, after it reported a connection failure)
/// is never counted, and a flag read a little late only delays the relaunch.
#[derive(Debug, Default)]
pub(crate) struct Panicked {
    engine: AtomicBool,
    io: AtomicBool,
}

/// Sets its flag when it is dropped by the unwinding of a panic.
struct MarkPanic<'a>(&'a AtomicBool);

impl Drop for MarkPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}

impl Threads {
    /// Whether the engine or the I/O thread panicked.
    pub(crate) fn any_panicked(&self) -> bool {
        self.panicked.engine.load(Ordering::SeqCst) || self.panicked.io.load(Ordering::SeqCst)
    }

    /// Stops the I/O side (the engine thread got its own shutdown command) and waits
    /// for both threads.
    pub(crate) fn join(self) -> Result<(), HostError> {
        let _ = self.io_commands.send(IoCommand::Shutdown);
        let engine = self.engine.join();
        let io = self.io.join();
        match (engine, io) {
            (Ok(()), Ok(())) => Ok(()),
            _ => Err(HostError::EnginePanicked),
        }
    }
}

/// The context list of `config` (no network).
pub(crate) fn read_contexts(config: &LiveConfig) -> ContextList {
    setup::read_contexts(config)
}

/// The context list of `config` for the launch rule, and whether the kubeconfig holds
/// its `current-context` whole (no network; see `setup::read_launch_contexts`).
pub(crate) fn read_launch_contexts(config: &LiveConfig) -> (ContextList, bool) {
    setup::read_launch_contexts(config)
}

/// Checks a kubeconfig file opened in the app (no network; see
/// `setup::check_kubeconfig_file`): the names of its contexts.
pub(crate) fn check_kubeconfig_file(path: &std::path::Path) -> Result<Vec<String>, (Code, Params)> {
    setup::check_kubeconfig_file(path).map_err(|failure| (failure.code, failure.params))
}

/// The absolute paths of the launch sources of `config` (see
/// `setup::launch_source_paths`).
pub(crate) fn launch_source_paths(config: &LiveConfig) -> Vec<PathBuf> {
    setup::launch_source_paths(config)
}

/// Refuses a file opened in the app whose contexts are all listed already (see
/// `setup::check_new_contexts`).
pub(crate) fn check_new_contexts(
    config: &LiveConfig,
    path: &std::path::Path,
    names: &[String],
) -> Result<(), (Code, Params)> {
    setup::check_new_contexts(config, path, names).map_err(|failure| (failure.code, failure.params))
}

/// Reads the plugin environment of `env` and describes it (`kd print-env`).
pub(crate) fn describe_plugin_env(env: &crate::live::PluginEnv) -> crate::live::PluginEnvSummary {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        return crate::live::PluginEnvSummary::default();
    };
    let (resolved, source) = runtime.block_on(io::read_plugin_env(env));
    let path = resolved
        .expose("PATH")
        .map(|path| {
            std::env::split_paths(path)
                .map(|entry| entry.display().to_string())
                .collect()
        })
        .unwrap_or_default();
    let mut names: Vec<String> = resolved.names().map(str::to_string).collect();
    names.sort_unstable();
    crate::live::PluginEnvSummary {
        source: source.unwrap_or_else(|| String::from("given")),
        path,
        names,
    }
}

/// Starts the live host: reads the kubeconfig and the startup partition, publishes the
/// snapshot, then starts both threads.
pub(crate) fn start(
    mut config: LiveConfig,
    waker: Option<Waker>,
    backend: Backend,
) -> Result<LiveHost, HostError> {
    // The plugin folders added in the app ("Add folder…") are searched after the
    // `extra_path` of the settings, for the plugin and for kubectl alike.
    config.settings.extra_path = config.plugin_extra_path();
    if matches!(backend, Backend::Network) {
        // Many watches and their connections; once per process is
        // enough, a second call changes nothing.
        let limit = kd_core::transport::raise_open_files_limit();
        tracing::debug!(?limit, "open files limit");
    }
    let prepared = setup::prepare(&config);
    // The context opened becomes the last one once the host runs (below), when its
    // auth is supported (which ends the first launch): an open that cannot succeed (an
    // oidc context, a failed start) is never recorded.
    let last_context = match (&config.preferences, &prepared.target) {
        (Some(preferences), Ok(target)) if target.spec.auth.unsupported.is_none() => {
            Some((preferences.clone(), target.name.clone()))
        }
        _ => None,
    };
    let saved_forwards = match &prepared.target {
        Ok(target) => {
            let file = target
                .tag
                .as_deref()
                .and_then(|tag| layout::StoreLayout::new(&config.dirs).forwards_file(tag));
            crate::port_forward::SavedForwards::open(file, &target.name)
        }
        Err(_) => crate::port_forward::SavedForwards::default(),
    };
    if matches!(backend, Backend::Network) {
        eviction::schedule_once(config.dirs.cache.clone());
    }
    let now = system_now();
    let channels = EngineChannels::new(config.event_capacity);
    let handles = channels.ui_handles();
    let engine_config = EngineConfig {
        store_path: prepared.startup.store.clone(),
        event_capacity: config.event_capacity.max(1),
    };
    // Taken before the store opens: the eviction may be working on this partition.
    let claim = eviction::claim(prepared.startup.store.as_deref());
    let mut engine = Engine::with_channels(engine_config, &channels, 1, now)
        .map_err(|error| engine_error(&error))?;
    engine
        .load_snapshot(now)
        .map_err(|error| engine_error(&error))?;
    let had_cache = prepared.startup.store.is_some() && !engine.state().freshness.is_empty();

    let status = Arc::new(Mutex::new(HostStatus::default()));
    let (control_sender, control_receiver) = unbounded();
    let (input_sender, input_receiver) = unbounded();
    let (io_sender, io_receiver) = mpsc::unbounded_channel();
    let (news_sender, news_receiver) = mpsc::channel(STREAM_NEWS_IN_FLIGHT);
    let (assistant_sender, assistant_receiver) = mpsc::unbounded_channel();
    let palette = crate::palette::PaletteCell::new();
    let shells = Arc::new(crate::shell_sessions::Sessions::new(waker.clone()));
    let (files_sender, files_receiver) = mpsc::unbounded_channel();
    let copies = Arc::new(crate::file_copies::Copies::new(waker.clone(), files_sender));
    let (helm_sender, helm_receiver) = mpsc::unbounded_channel();
    let changes = Arc::new(crate::helm_changes::Changes::new(
        waker.clone(),
        helm_sender,
    ));
    let charts = config.dirs.cache.join("helm");

    let engine_loop = engine_loop::EngineLoop::new(engine_loop::LoopParts {
        engine,
        channels,
        control: control_receiver,
        inputs: input_receiver,
        stream_news: news_receiver,
        io: io_sender.clone(),
        status: Arc::clone(&status),
        waker,
        tick_ms: config.tick_ms,
        event_capacity: config.event_capacity,
        context: prepared
            .target
            .as_ref()
            .ok()
            .map(|target| target.name.clone()),
        kubeconfig_files: prepared
            .target
            .as_ref()
            .map(|target| target.kubeconfig_files.clone())
            .unwrap_or_default(),
        settings: config.settings.clone(),
        claim,
        palette: palette.clone(),
        assistant_jobs: assistant_sender,
        preferences: config.preferences.clone(),
        key_store: Arc::clone(&config.key_store),
        notifier: config.notifier.clone(),
        saved_forwards,
    });
    let panicked = Arc::new(Panicked::default());
    let engine_thread = std::thread::Builder::new()
        .name("kd-engine".to_string())
        .spawn({
            let panicked = Arc::clone(&panicked);
            move || {
                let _mark = MarkPanic(&panicked.engine);
                engine_loop.run();
            }
        })
        .map_err(|_| HostError::SpawnFailed)?;

    let report = crate::diagnostic_report::ReportSource {
        key: prepared.key.clone(),
        logs: Some(config.dirs.logs.clone()),
    };
    let io_context = io::IoContext {
        config,
        target: prepared.target,
        key: prepared.key,
        startup: prepared.startup,
        had_cache,
        backend,
        inputs: input_sender,
        stream_news: news_sender,
        commands: io_receiver,
        seq: Arc::new(AtomicU64::new(0)),
        assistant_jobs: assistant_receiver,
        shells: Arc::clone(&shells),
        files: files_io::FilesService {
            copies: Arc::clone(&copies),
            tasks: files_receiver,
        },
        helm: helm_io::HelmService {
            changes: Arc::clone(&changes),
            tasks: helm_receiver,
            charts,
        },
    };
    let io_thread = std::thread::Builder::new()
        .name("kd-io".to_string())
        .spawn({
            let panicked = Arc::clone(&panicked);
            move || {
                let _mark = MarkPanic(&panicked.io);
                io::run_on_own_runtime(io_context);
            }
        });
    let io_thread = match io_thread {
        Ok(thread) => thread,
        Err(_) => {
            let _ = control_sender.send(crate::host::HostCommand::Shutdown);
            let _ = engine_thread.join();
            return Err(HostError::SpawnFailed);
        }
    };
    // Saved before the start returns: it ends the first launch, so the next launch
    // without `--context` opens the kubeconfig's current-context (`crate::launch`); a
    // relaunch after a core panic passes `--context` itself.
    if let Some((preferences, name)) = last_context
        && let Some(thread) = preferences.set_last_context(&name)
    {
        let _ = thread.join();
    }

    Ok(LiveHost {
        pods: handles.pods,
        external_secrets: handles.external_secrets,
        kinds: handles.kinds,
        kind_view: handles.kind_view,
        palette,
        fleet: handles.fleet,
        usage: handles.usage,
        shells: crate::pod_shell::PodShells(shells),
        files: crate::pod_files::PodFiles(copies),
        releases: crate::release_changes::ReleaseChanges(changes),
        events: EventReceiver {
            events: handles.events,
        },
        commands: CommandSender {
            control: control_sender,
        },
        contexts: prepared.contexts.contexts,
        status,
        report,
        threads: Some(Threads {
            engine: engine_thread,
            io: io_thread,
            io_commands: io_sender,
            panicked,
        }),
    })
}

/// The host error of an engine that cannot start.
fn engine_error(error: &kd_core::engine::EngineError) -> HostError {
    match error {
        kd_core::engine::EngineError::Store(store) => {
            HostError::EngineFailed { code: store.code() }
        }
    }
}

#[cfg(test)]
mod thread_tests {
    use super::*;

    /// Runs `body` on a thread marked like the engine thread, and waits for its end.
    fn run_marked(flags: &Arc<Panicked>, body: fn()) -> Joinable {
        let flags = Arc::clone(flags);
        let thread = std::thread::spawn(move || {
            let _mark = MarkPanic(&flags.engine);
            body();
        });
        while !thread.is_finished() {
            std::thread::yield_now();
        }
        thread
    }

    fn threads(engine: Joinable, panicked: Arc<Panicked>) -> Threads {
        let (io_commands, _receiver) = mpsc::unbounded_channel();
        Threads {
            engine,
            io: std::thread::spawn(|| {}),
            io_commands,
            panicked,
        }
    }

    #[test]
    fn only_a_thread_that_panicked_stops_the_core() {
        let flags = Arc::new(Panicked::default());
        let returned = threads(run_marked(&flags, || {}), Arc::clone(&flags));
        assert!(!returned.any_panicked(), "a thread that returned");

        let flags = Arc::new(Panicked::default());
        let engine = run_marked(&flags, || panic!("kd-test: an engine panic"));
        assert!(threads(engine, flags).any_panicked());
    }
}
