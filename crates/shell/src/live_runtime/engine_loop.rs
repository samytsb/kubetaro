//! The `kd-engine` thread of the live host: applies watch deltas, ticks the engine,
//! keeps the host status and forwards the connection changes to the UI.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, select};
use kd_api::codes::param;
use kd_api::connection::{AccessLimit, ConnectionEvent, ConnectionState, EsoApiState};
use kd_api::detail::LogTarget;
use kd_api::protected::ProtectedAction;
use kd_api::time::is_due;
use kd_api::view::TableId;
use kd_api::{
    Code, Command, CommandMessage, ConnectionStatus, Envelope, Event, EventMessage, Freshness,
    Generation, Kind, ObjectKey, Params, Scope, UnixMillis,
};
use kd_core::engine::{Engine, EngineChannels, EngineConfig};
use kd_core::live::params_of;
use kd_core::model::{Delta, DeltaOp};
use kd_core::resources::{KindFeed, ObjectOutcome};
use kd_core::table::CommandOutcome;
use kd_core::workload_pods;
use tokio::sync::mpsc::UnboundedSender;

use super::cut::{Cuts, Page};
use super::eviction::PartitionClaim;
use super::io::is_network_code;
use super::store_check::StoreCheck;
use super::watches::LimitSort;
use super::{
    ConnectionUpdate, EngineInput, Interest, IoCommand, STREAM_NEWS_IN_FLIGHT, StreamNews,
};
use crate::access::{AccessHost, Sees, is_access_command};
use crate::argo_runs::ArgoRunsHost;
use crate::assistant_host::{AssistantHost, AssistantJob, Held, is_assistant_command};
use crate::clock::system_now;
use crate::compare::{CompareHost, CompareTask, compare_request};
use crate::compliance::{ComplianceHost, is_compliance_command};
use crate::deletion::DeletionHost;
use crate::detail::{DetailAction, DetailHost, DetailInput, PodsNow, detail_host_handles};
use crate::helm_content::{ReleaseGate, ReleaseHost, is_release_command};
use crate::host::{
    HostCommand, HostPhase, HostStatus, ListProgress, MAX_RECENT_ERRORS, RecentError, Waker,
};
use crate::incident_host::{IncidentHost, incident_request};
use crate::kinds::{KindAction, WhyRead};
use crate::port_forward::{
    PortForwardHost, SavedForwards, is_port_forward_command, is_port_forward_stop_command,
};
use crate::protected::{
    DeleteResult, EditResult, ExecGate, Gate, ProtectedHost, ProtectedInput, ProtectedTask,
    is_protected_command, is_protected_stop_command,
};
use crate::reach::{ReachHost, is_cut};
use crate::rollout::RolloutHost;
use crate::scaling::ScalingHost;
use crate::scans::{ScansHost, is_scans_command};
use crate::secret_values::{
    SecretValuesGate, SecretValuesHost, SecretValuesInput, SecretValuesResult, SecretValuesTask,
    is_secret_values_command,
};
use crate::settings::Settings;
use crate::sizing::{SizingHost, is_sizing_command};
use crate::status_parts::{cached_count, object_counts, scope_states};
use crate::talk::{TalkHost, is_talk_command};
use crate::upgrade::{UpgradeHost, is_upgrade_command};
use crate::usage_history::{UsageHistoryHost, is_usage_history_command};
use crate::volume_usage::{VolumeUsageHost, is_volume_usage_command};
use crate::volume_watch::VolumeWatch;

/// Deltas applied between two ticks at most, so that a burst never starves the UI of
/// published views.
const MAX_DELTAS_PER_STEP: usize = 5_000;

/// How often the namespaces of interest are computed again.
const INTEREST_INTERVAL_MS: i64 = 500;

/// How often the Pods of the workload whose logs are read are looked at again.
const LOG_PODS_REFRESH_MS: i64 = 250;

/// A watch does not reach the cluster once it failed this many times in a row. Once is not
/// enough: the watches share a connection, which a load balancer may close at any time.
const LOST_AFTER: u32 = 2;

/// How often the wall clock is compared with the monotonic clock (a 5 s tick).
const WAKE_CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// A jump of the wall clock against the monotonic clock larger than this (two ticks)
/// is a wake-up or a clock change.
const WAKE_JUMP_MS: i64 = 10_000;

/// What the engine thread is built from.
pub(crate) struct LoopParts {
    pub(crate) engine: Engine,
    pub(crate) channels: EngineChannels,
    pub(crate) control: Receiver<HostCommand>,
    pub(crate) inputs: Receiver<EngineInput>,
    /// The bounded channel of the log stream news.
    pub(crate) stream_news: tokio::sync::mpsc::Receiver<StreamNews>,
    pub(crate) io: UnboundedSender<IoCommand>,
    pub(crate) status: Arc<Mutex<HostStatus>>,
    pub(crate) waker: Option<Waker>,
    pub(crate) tick_ms: u64,
    pub(crate) event_capacity: usize,
    pub(crate) context: Option<String>,
    /// The kubeconfig files of the app (the command to copy when kubectl is missing), until
    /// [`ConnectionUpdate::Context`] gives those of the attempt.
    pub(crate) kubeconfig_files: Vec<PathBuf>,
    /// The settings (the exec shell).
    pub(crate) settings: Settings,
    /// The claim on the partition folder of the engine's store, so the eviction leaves
    /// it alone.
    pub(crate) claim: Option<PartitionClaim>,
    /// The cell of the command palette index the UI holds.
    pub(crate) palette: crate::palette::PaletteCell,
    /// The jobs of the assistant, read by its service task on the I/O side.
    pub(crate) assistant_jobs: UnboundedSender<AssistantJob>,
    /// The preferences (the settings of the assistant are read at each question).
    pub(crate) preferences: Option<crate::settings::PreferencesWriter>,
    /// The key store of the assistant: only asked here whether it keeps a key in memory.
    pub(crate) key_store: Arc<dyn crate::assistant::ApiKeyStore>,
    /// Who shows the notifications of the new problems.
    pub(crate) notifier: Option<Arc<dyn crate::issue_news::IssueNotifier>>,
    /// The port-forwards used before in the context.
    pub(crate) saved_forwards: SavedForwards,
}

/// One initial list followed by the status.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ListTrack {
    scope: Scope,
    /// Objects of the scope in the cache when the list started ("~50 000").
    expected: usize,
    done: bool,
}

/// The engine thread.
pub(crate) struct EngineLoop {
    engine: Engine,
    channels: EngineChannels,
    /// The UI side of the event channel, only to know whether events wait.
    events: Receiver<EventMessage>,
    control: Receiver<HostCommand>,
    inputs: Receiver<EngineInput>,
    stream_news: tokio::sync::mpsc::Receiver<StreamNews>,
    io: UnboundedSender<IoCommand>,
    status: Arc<Mutex<HostStatus>>,
    waker: Option<Waker>,
    tick: Duration,
    event_capacity: usize,
    connection: ConnectionStatus,
    /// The session of the I/O thread runs. A renewal of the credentials (`Connecting`,
    /// `Interactive`) does not close it.
    session_open: bool,
    /// Whether the cluster answered at the last step.
    reached: bool,
    /// The pages the network cut.
    cuts: Cuts,
    /// Who the user is was decided once: the next engine is for somebody else.
    signed_in: bool,
    /// The running watches, with how many times in a row each one failed to reach the cluster.
    /// One that is refused is not here: it says nothing of the network.
    reaching: BTreeMap<Scope, u32>,
    /// What the detail asked for since another user signed in: it waits for the session, which
    /// is on its way, instead of being told offline. `None` otherwise.
    waiting: Option<Vec<DetailAction>>,
    /// The confirmed writes that create or delete something that defines kinds.
    defining: BTreeSet<u64>,
    lists: Vec<ListTrack>,
    errors: VecDeque<RecentError>,
    /// The table commands that must survive an engine rebuild (filter, namespace,
    /// sort, view, selection per table) and the requested chain.
    sticky: BTreeMap<(u8, u8), Command>,
    chain: Option<ObjectKey>,
    /// The overview subscription, replayed on the next engine.
    overview: Option<kd_api::OverviewRange>,
    /// The issue subscription, replayed on the next engine (which also keeps the issues
    /// resolved today).
    issues: bool,
    /// The page of what changed that is open, replayed on the next engine.
    changes: Option<kd_api::ChangeQuery>,
    /// Namespaces of the selected Pod and of the chain start.
    selected_namespaces: BTreeSet<String>,
    /// The namespaces picked for every list (the last `SetNamespace` of the Pods
    /// table): watched first when a cluster-wide watch is refused.
    picked_namespaces: BTreeSet<String>,
    interest: Interest,
    last_interest_at: Option<UnixMillis>,
    wake: WakeDetector,
    last_status: Option<HostStatus>,
    status_gen: u64,
    last_view_gen: u64,
    /// The snapshot of the Overview published last: the UI wakes when it moved.
    last_fleet_revision: u32,
    /// The reading of metrics-server published last: the UI wakes when it moved.
    last_usage_revision: u32,
    /// The context generation of the current engine.
    context_gen: u64,
    /// The YAML request and the log session of the detail view.
    detail: DetailHost,
    /// When the Pods of the workload whose logs are read were last looked at.
    log_pods_at: UnixMillis,
    /// The generic browser.
    kinds: crate::kinds::KindHost,
    /// The confirmation, exec and delete of the protected actions.
    protected: ProtectedHost,
    /// "Afficher les valeurs": the values of the Secret open in the detail.
    secret_values: SecretValuesHost,
    /// "Afficher le contenu": the content of the Helm release open in the detail.
    release: ReleaseHost,
    /// The versions of the Deployment of the open detail.
    rollout: RolloutHost,
    argo_runs: ArgoRunsHost,
    /// The way of a request from the Service, the Ingress or the HTTPRoute of the open
    /// detail.
    reach: ReachHost,
    /// What keeps the object of the detail that is being deleted.
    deletion: DeletionHost,
    /// The road of a scale-up from the object of the open detail, and the room for a Pod.
    scaling: ScalingHost,
    /// The CPU and memory of the past.
    usage_history: UsageHistoryHost,
    /// How full the volumes of the claims are, while they show.
    volume_usage: VolumeUsageHost,
    /// The volumes nearly full, whatever shows: they are issues.
    volume_watch: VolumeWatch,
    /// The access rights.
    access: AccessHost,
    /// Who can talk to whom.
    talk: TalkHost,
    /// What the workloads ask for beside what they used.
    sizing: SizingHost,
    /// What to settle before an upgrade.
    upgrade: UpgradeHost,
    /// What the scanners and the policy engines wrote.
    scans: ScansHost,
    /// The rules of the policy engines.
    compliance: ComplianceHost,
    /// Two sides, put side by side.
    compare: CompareHost,
    incident: IncidentHost,
    /// The port-forwards of this host.
    forwards: PortForwardHost,
    /// The cluster assistant of this host.
    assistant: AssistantHost,
    /// The namespace the context names.
    context_namespace: Option<String>,
    /// The claim on the partition folder of the engine's store.
    claim: Option<PartitionClaim>,
    /// The `quick_check` of the engine's store.
    store_check: StoreCheck,
    kubeconfig_files: Vec<PathBuf>,
    settings: Settings,
    /// The index of the command palette, built while the UI wants it.
    palette: crate::palette_build::PalettePublisher,
    /// Whether kubectl is on the resolved PATH (`None` before the environment is read).
    kubectl_found: Option<bool>,
    /// How the resolved PATH was read.
    path_source: Option<String>,
    /// The new problems, for the notifications.
    news: super::news::NewsTeller,
}

impl EngineLoop {
    /// The loop, before its thread starts.
    pub(crate) fn new(parts: LoopParts) -> Self {
        let connection = ConnectionStatus {
            context: parts.context,
            state: ConnectionState::Starting,
            ..ConnectionStatus::default()
        };
        let context_gen = parts.engine.context_gen();
        EngineLoop {
            engine: parts.engine,
            events: parts.channels.ui_handles().events,
            kinds: crate::kinds::KindHost::new(
                &parts.channels,
                kd_api::resources::KindList {
                    kinds: kd_core::kinds::builtin_kinds(),
                    ..kd_api::resources::KindList::default()
                },
                false,
            ),
            channels: parts.channels,
            control: parts.control,
            inputs: parts.inputs,
            stream_news: parts.stream_news,
            io: parts.io,
            status: parts.status,
            waker: parts.waker,
            tick: Duration::from_millis(parts.tick_ms.max(1)),
            event_capacity: parts.event_capacity,
            connection,
            session_open: false,
            reached: false,
            cuts: Cuts::default(),
            signed_in: false,
            reaching: BTreeMap::new(),
            waiting: None,
            defining: BTreeSet::new(),
            lists: Vec::new(),
            errors: VecDeque::new(),
            sticky: BTreeMap::new(),
            chain: None,
            overview: None,
            issues: false,
            changes: None,
            selected_namespaces: BTreeSet::new(),
            picked_namespaces: BTreeSet::new(),
            interest: Interest::default(),
            last_interest_at: None,
            wake: WakeDetector::new(system_now(), Instant::now()),
            last_status: None,
            status_gen: 0,
            last_view_gen: 0,
            last_fleet_revision: 0,
            last_usage_revision: 0,
            context_gen,
            detail: DetailHost::new(),
            log_pods_at: 0,
            protected: ProtectedHost::new(),
            secret_values: SecretValuesHost::new(),
            release: ReleaseHost::default(),
            rollout: RolloutHost::new(),
            argo_runs: ArgoRunsHost::new(),
            reach: ReachHost::new(),
            deletion: DeletionHost::new(),
            scaling: ScalingHost::new(),
            usage_history: UsageHistoryHost::new(),
            volume_usage: VolumeUsageHost::new(),
            volume_watch: VolumeWatch::default(),
            access: AccessHost::new(),
            talk: TalkHost::new(),
            sizing: SizingHost::new(),
            upgrade: UpgradeHost::new(),
            scans: ScansHost::new(),
            compliance: ComplianceHost::new(),
            compare: CompareHost::new(),
            incident: IncidentHost::new(),
            forwards: PortForwardHost::new(parts.saved_forwards),
            assistant: AssistantHost::new(parts.assistant_jobs, parts.preferences, parts.key_store),
            context_namespace: None,
            claim: parts.claim,
            store_check: StoreCheck::new(system_now()),
            kubeconfig_files: parts.kubeconfig_files,
            settings: parts.settings,
            palette: crate::palette_build::PalettePublisher::new(parts.palette),
            kubectl_found: None,
            path_source: None,
            news: super::news::NewsTeller::new(parts.notifier),
        }
    }

    /// Runs until [`HostCommand::Shutdown`] or until the UI side is gone.
    pub(crate) fn run(mut self) {
        let mut deadline = Instant::now();
        loop {
            let has_news = self.step(system_now());
            if has_news && let Some(waker) = &self.waker {
                waker();
            }
            deadline += self.tick;
            let now = Instant::now();
            if deadline < now {
                deadline = now;
            }
            if !self.wait_until(deadline) {
                self.engine.publish(system_now());
                self.connection.state = ConnectionState::Offline;
                self.write_status(system_now(), HostPhase::Stopped);
                let _ = self.io.send(IoCommand::Shutdown);
                if let Some(waker) = &self.waker {
                    waker();
                }
                return;
            }
        }
    }

    /// Handles commands and inputs until `deadline`; returns `false` on shutdown.
    fn wait_until(&mut self, deadline: Instant) -> bool {
        loop {
            let timeout = deadline.saturating_duration_since(Instant::now());
            select! {
                recv(self.control) -> command => match command {
                    Ok(HostCommand::Shutdown) | Err(_) => return false,
                    Ok(command) => self.handle(command),
                },
                recv(self.inputs) -> input => match input {
                    Ok(input) => self.apply_input(input, system_now()),
                    // The I/O side stopped: keep serving the cache.
                    Err(_) => {
                        std::thread::sleep(timeout);
                        return true;
                    }
                },
                default(timeout) => return true,
            }
            if Instant::now() >= deadline {
                return true;
            }
        }
    }

    /// One tick: waiting inputs, the engine tick, the namespaces of interest, the wake
    /// check and the status. Returns whether the UI has something new.
    fn step(&mut self, now: UnixMillis) -> bool {
        for _ in 0..MAX_DELTAS_PER_STEP {
            match self.inputs.try_recv() {
                Ok(input) => self.apply_input(input, now),
                Err(_) => break,
            }
        }
        self.pump_group();
        self.pump_create();
        if self.wake.check(now, Instant::now()) {
            tracing::info!("wall clock jump or wake-up: every watch restarts");
            self.engine.note_wake(now);
            self.record_error(now, Code::WatchClockJump, None, None);
            self.send_event(Event::Notice {
                code: Code::WatchClockJump,
                params: Params::new(),
            });
            let _ = self.io.send(IoCommand::RestartWatches);
            for task in self.forwards.woke(now) {
                let _ = self.io.send(IoCommand::PortForward(task));
            }
        }
        self.apply_stream_news();
        self.note_reach();
        self.engine.note_offline(matches!(
            self.connection.shown_state(),
            ConnectionState::Offline | ConnectionState::Failed { .. }
        ));
        // Before the engine: its issue list is computed with them.
        let connected = self.reaches_cluster();
        self.note_network(connected, now);
        if let Some(task) = self.volume_watch.tick(now, connected) {
            let _ = self.io.send(IoCommand::VolumeWatch(task));
        }
        if let Some(full) = self.volume_watch.take_news() {
            self.engine.note_full_volumes(full);
        }
        self.engine.tick(now);
        if self.session_open
            && let Some(ask) = self.engine.detail_events_to_read(now)
        {
            let _ = self.io.send(IoCommand::Kinds(KindAction::FetchEvents(ask)));
        }
        // A reading of metrics-server, or the Nodes and the Pods that complete the last one.
        if self.engine.usage_revision() != self.last_usage_revision {
            self.kinds.set_node_meters(self.engine.node_meters());
        }
        self.store_check.tick(&mut self.engine, now);
        if now < self.log_pods_at || now >= self.log_pods_at + LOG_PODS_REFRESH_MS {
            self.sync_log_pods(now);
        }
        let loaded = self.phase() == HostPhase::Live;
        self.news.tick(&self.engine, self.session_open, loaded, now);
        let detail_sent = self.detail.flush(self.engine.generation(), &self.channels);
        let connected = self.may_read(self.volume_usage.holds());
        // Before the lists: they are published with the numbers.
        let (volumes_task, volumes) =
            self.volume_usage
                .tick(now, connected, &self.engine, &self.kinds);
        if let Some(task) = volumes_task {
            let _ = self.io.send(IoCommand::VolumeUsage(task));
        }
        if let Some(volumes) = volumes {
            self.kinds.set_volumes(volumes);
        }
        let volumes_sent = self
            .volume_usage
            .flush(self.engine.generation(), &self.channels);
        let kinds_sent = self.kinds.tick(now, &self.engine, &self.channels);
        self.dispatch_kinds();
        self.protected.tick_group(now);
        let protected_sent = self
            .protected
            .flush(self.engine.generation(), &self.channels);
        let values_sent = self
            .secret_values
            .flush(self.engine.generation(), &self.channels);
        // kubectl signs in by itself: a lost forward waits until the login of the app is over.
        let gate = group_gate(
            &self.connection,
            *self.connection.shown_state() == ConnectionState::Connected,
        );
        for task in self.forwards.tick(now, &gate, self.engine.state()) {
            let _ = self.io.send(IoCommand::PortForward(task));
        }
        let release_sent = self.release.flush(self.engine.generation(), &self.channels);
        let connected = self.may_read(self.rollout.holds());
        if let Some(task) = self.rollout.tick(now, connected, &self.kinds) {
            let _ = self.io.send(IoCommand::Rollout(task));
        }
        let rollout_sent = self.rollout.flush(self.engine.generation(), &self.channels);
        let connected = self.may_read(self.argo_runs.holds());
        if let Some(task) = self.argo_runs.tick(now, connected, &self.kinds) {
            let _ = self.io.send(IoCommand::ArgoRuns(task));
        }
        let runs_sent = self
            .argo_runs
            .flush(self.engine.generation(), &self.channels);
        let kinds = self.kinds.kinds();
        let connected = self.may_read(self.reach.holds());
        if let Some(task) = self.reach.tick(now, connected, self.engine.state(), kinds) {
            let _ = self.io.send(IoCommand::Reach(task));
        }
        let reach_sent = self.reach.flush(self.engine.generation(), &self.channels);
        let state = self.engine.state();
        let connected = self.may_read(self.deletion.holds());
        if let Some(task) = self.deletion.tick(now, connected, state, &self.kinds) {
            let _ = self.io.send(IoCommand::Deletion(task));
        }
        let generation = self.engine.generation();
        let deletion_sent = self.deletion.flush(generation, &self.channels);
        let kinds = self.kinds.kinds();
        let connected = self.may_read(self.scaling.holds());
        if let Some(task) = self.scaling.tick(now, connected, state, kinds) {
            let _ = self.io.send(IoCommand::Scaling(task));
        }
        let scaling_sent = self.scaling.flush(generation, &self.channels);
        let connected = self.may_read(self.usage_history.holds());
        if let Some(task) = self.usage_history.tick(now, connected, &self.kinds) {
            let _ = self.io.send(IoCommand::UsageHistory(task));
        }
        let history_sent = self
            .usage_history
            .flush(self.engine.generation(), &self.channels);
        let sees = Sees {
            kinds: &self.kinds,
            pods: self.engine.pod_index(),
            context_namespace: self.context_namespace.as_deref(),
        };
        let connected = self.page_may_read(Page::Access, self.access.holds(), now);
        if let Some(task) = self.access.tick(connected, sees) {
            let _ = self.io.send(IoCommand::Access(task));
        }
        let access_sent = self.access.flush(self.engine.generation(), &self.channels);
        if self.talk.is_open() {
            let sees = crate::talk::Sees {
                state: self.engine.state(),
                kinds: &self.kinds,
            };
            let connected = self.page_may_read(Page::Talk, self.talk.holds(sees), now);
            if let Some(task) = self.talk.tick(connected, sees, now) {
                let _ = self.io.send(IoCommand::Talk(task));
            }
        }
        let talk_sent = self.talk.flush(self.engine.generation(), &self.channels);
        if self.sizing.is_open() {
            let sees = crate::sizing::Sees {
                state: self.engine.state(),
                holds_pods: self.engine.holds_pods(),
                kinds: &self.kinds,
                offered: self.engine.offered(),
            };
            let connected = self.page_may_read(Page::Sizing, self.sizing.holds(), now);
            for task in self.sizing.tick(connected, sees, now) {
                let _ = self.io.send(IoCommand::Sizing(task));
            }
        }
        let sizing_sent = self.sizing.flush(self.engine.generation(), &self.channels);
        let connected = self.page_may_read(Page::Upgrade, self.upgrade.holds(), now);
        if let Some(task) = self.upgrade.tick(connected) {
            let _ = self.io.send(IoCommand::Upgrade(task));
        }
        let upgrade_sent = self.upgrade.flush(self.engine.generation(), &self.channels);
        if self.scans.is_open() {
            let sees = crate::scans::Sees {
                state: self.engine.state(),
                holds_pods: self.engine.holds_pods(),
                kinds: &self.kinds,
            };
            let connected = self.page_may_read(Page::Scans, self.scans.holds(), now);
            for task in self.scans.tick(connected, sees, now) {
                let _ = self.io.send(IoCommand::Scans(task));
            }
        }
        let scans_sent = self.scans.flush(self.engine.generation(), &self.channels);
        if self.compliance.is_open() {
            let sees = crate::scans::Sees {
                state: self.engine.state(),
                holds_pods: self.engine.holds_pods(),
                kinds: &self.kinds,
            };
            let connected = self.page_may_read(Page::Compliance, self.compliance.holds(), now);
            for task in self.compliance.tick(connected, sees, now) {
                let _ = self.io.send(IoCommand::Compliance(task));
            }
        }
        let compliance_sent = self
            .compliance
            .flush(self.engine.generation(), &self.channels);
        let connected = self.may_read(self.compare.holds());
        if let Some(task) = self.compare.tick(connected) {
            let _ = self.io.send(IoCommand::Compare(task));
        }
        let compare_sent = self.compare.flush(self.engine.generation(), &self.channels);
        let incident_sent = self
            .incident
            .flush(self.engine.generation(), &self.channels);
        let forwards_sent = self
            .forwards
            .flush(self.engine.generation(), &self.channels);
        let assistant_sent = self
            .assistant
            .flush(self.engine.generation(), &self.channels);
        self.update_interest(now);
        let palette_built = self.palette.tick(now, &self.engine, &self.kinds);
        let status_changed = self.write_status(now, self.phase());
        let view_gen = self.engine.view_gen();
        let view_changed = view_gen != self.last_view_gen;
        self.last_view_gen = view_gen;
        let fleet_revision = self.engine.fleet_revision();
        let fleet_published = fleet_revision != self.last_fleet_revision;
        self.last_fleet_revision = fleet_revision;
        let usage_revision = self.engine.usage_revision();
        let usage_published = usage_revision != self.last_usage_revision;
        self.last_usage_revision = usage_revision;
        view_changed
            || fleet_published
            || usage_published
            || status_changed
            || detail_sent
            || protected_sent
            || values_sent
            || release_sent
            || rollout_sent
            || runs_sent
            || reach_sent
            || deletion_sent
            || scaling_sent
            || history_sent
            || volumes_sent
            || access_sent
            || talk_sent
            || sizing_sent
            || upgrade_sent
            || scans_sent
            || compliance_sent
            || compare_sent
            || incident_sent
            || forwards_sent
            || assistant_sent
            || kinds_sent
            || palette_built
            || !self.events.is_empty()
    }

    /// Handles a UI command.
    fn handle(&mut self, command: HostCommand) {
        let HostCommand::Ui(message) = command else {
            // `Shutdown` never reaches here: `wait_until` stops on it.
            return;
        };
        if let Command::Connection { request } = &message.body {
            let _ = self.io.send(IoCommand::Connection(request.clone()));
            return;
        }
        if message.body.reads_again() && message.generation.context_gen == self.engine.context_gen()
        {
            self.read_kinds(WhyRead::Refreshed);
        }
        if is_assistant_command(&message.body) {
            // Only a question is tied to its context (never to a view).
            let stale = message.generation.context_gen != self.engine.context_gen();
            let held = Held {
                engine: &self.engine,
                kinds: &self.kinds,
                context: self.connection.context.as_deref(),
                connected: self.reaches_cluster(),
                now: system_now(),
            };
            self.assistant.handle(&message.body, stale, &held);
            return;
        }
        if is_usage_history_command(&message.body) {
            let stale = message.generation.context_gen != self.engine.context_gen();
            let connected = self.reaches_cluster();
            if matches!(message.body, Command::FindPrometheus) && !stale {
                self.volume_usage.setting_opened(system_now());
            }
            let task = self
                .usage_history
                .handle(&message.body, stale, connected, system_now());
            if let Some(task) = task {
                let _ = self.io.send(IoCommand::UsageHistory(task));
            }
            return;
        }
        if is_volume_usage_command(&message.body) {
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.volume_usage.handle(&message.body, stale, system_now()) {
                let _ = self.io.send(IoCommand::VolumeUsage(task));
            }
            return;
        }
        if matches!(message.body, Command::WatchVolumes { .. }) {
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.volume_watch.handle(&message.body, stale) {
                let _ = self.io.send(IoCommand::VolumeWatch(task));
            }
            return;
        }
        if is_access_command(&message.body) {
            self.cuts.forget(Page::Access);
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.access.handle(&message.body, stale, system_now()) {
                let _ = self.io.send(IoCommand::Access(task));
            }
            return;
        }
        if is_talk_command(&message.body) {
            self.cuts.forget(Page::Talk);
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.talk.handle(&message.body, stale, system_now()) {
                let _ = self.io.send(IoCommand::Talk(task));
            }
            return;
        }
        if is_sizing_command(&message.body) {
            self.cuts.forget(Page::Sizing);
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.sizing.handle(&message.body, stale, system_now()) {
                let _ = self.io.send(IoCommand::Sizing(task));
            }
            return;
        }
        if is_upgrade_command(&message.body) {
            self.cuts.forget(Page::Upgrade);
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.upgrade.handle(&message.body, stale, system_now()) {
                let _ = self.io.send(IoCommand::Upgrade(task));
            }
            return;
        }
        if let Some(request) = incident_request(&message.body) {
            let stale = message.generation.context_gen != self.engine.context_gen();
            let connected = self.reaches_cluster();
            let state = self.engine.state();
            if let Some(task) = self.incident.handle(request, stale, connected, state) {
                let _ = self.io.send(IoCommand::Incident(task));
            }
            return;
        }
        if is_scans_command(&message.body) {
            self.cuts.forget(Page::Scans);
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.scans.handle(&message.body, stale, system_now()) {
                let _ = self.io.send(IoCommand::Scans(task));
            }
            return;
        }
        if is_compliance_command(&message.body) {
            self.cuts.forget(Page::Compliance);
            let stale = message.generation.context_gen != self.engine.context_gen();
            let task = self.compliance.handle(&message.body, stale, system_now());
            if let Some(task) = task {
                let _ = self.io.send(IoCommand::Compliance(task));
            }
            return;
        }
        if let Some(request) = compare_request(&message.body) {
            let stale = message.generation.context_gen != self.engine.context_gen();
            if let Some(task) = self.compare.handle(request, stale, system_now()) {
                let _ = self.io.send(IoCommand::Compare(task));
            }
            return;
        }
        if is_release_command(&message.body) {
            self.handle_release(&message);
            return;
        }
        if self.kinds.intercept(&message, system_now()) {
            self.dispatch_kinds();
            return;
        }
        self.remember(&message);
        let for_engine = self
            .kinds
            .engine_command(&message, &self.engine, system_now());
        let outcome = self.engine.handle_command(&for_engine);
        if is_secret_values_command(&message.body) {
            // A hide stops something: it runs whatever its generation.
            if outcome != CommandOutcome::Stale || matches!(message.body, Command::HideSecretValues)
            {
                let gate = SecretValuesGate {
                    connected: self.reaches_cluster(),
                    context: self.connection.context.as_deref(),
                    open_detail: self.detail.open_key(),
                    engine_held: matches!(&message.body, Command::ShowSecretValues { secret }
                        if self.engine.state().secrets.contains_key(secret)),
                };
                let tasks = self.secret_values.handle(&message.body, &gate);
                self.dispatch_secret_values(tasks);
            }
            return;
        }
        if is_protected_command(&message.body) {
            if outcome != CommandOutcome::Stale || is_protected_stop_command(&message.body) {
                // A delete request resolves its target first: its kind, the uid its
                // popup shows, what deleting it does.
                let delete = match &message.body {
                    Command::RequestProtectedAction {
                        action: ProtectedAction::Delete { object },
                    } => Some(super::delete_target::resolve(
                        &self.engine,
                        &self.kinds,
                        object,
                        self.compliance.uid_of(object),
                    )),
                    // Only the Pod whose page offers it: its Node does not answer.
                    Command::RequestProtectedAction {
                        action: ProtectedAction::ForceDelete { object },
                    } => Some(super::delete_target::resolve_forced(
                        &self.engine,
                        &self.kinds,
                        object,
                        self.deletion.forced(object),
                    )),
                    _ => None,
                };
                // An edit review plans its draft against the object its YAML tab
                // showed (kept by the detail host, never by the UI).
                let edit = match &message.body {
                    Command::ReviewEdit { object, draft } => Some(super::edit_target::resolve(
                        &self.kinds,
                        self.detail.edit_base(object),
                        object,
                        draft,
                    )),
                    _ => None,
                };
                // A scale, a restart, a cordon, a suspend or a trigger resolves its
                // target first: its kind, the uid and the replicas its popup shows, the
                // name of the Job of a trigger, its notes (from what the app holds). A
                // rollback and a request of an operator (refresh, sync, resync, renew) too.
                let write = match &message.body {
                    // Only what the page of its deletion offers.
                    Command::RequestProtectedAction {
                        action: ProtectedAction::RemoveFinalizer { object, finalizer },
                    } if !self.deletion.can_remove(object, finalizer) => {
                        Some(Err(super::operator_target::refused(object)))
                    }
                    Command::RequestProtectedAction {
                        action: action @ ProtectedAction::OrderPolicy { .. },
                    } => Some(super::policy_io::target(
                        &self.engine,
                        &self.kinds,
                        &self.compliance,
                        action,
                    )),
                    Command::RequestProtectedAction { action }
                        if super::operator_target::is_operator_action(action) =>
                    {
                        Some(super::operator_target::resolve(
                            &self.engine,
                            &self.kinds,
                            action,
                            None,
                        ))
                    }
                    Command::RequestProtectedAction { action } if action.is_write() => Some(
                        super::write_target::resolve(&self.kinds, action, system_now()),
                    ),
                    _ => None,
                };
                // A group resolves what is checked in the table the host holds: the UI
                // names no object.
                let group = match &message.body {
                    Command::RequestGroupAction { table, action } => {
                        let resolved = super::group_target::resolve(
                            &self.engine,
                            &self.kinds,
                            *table,
                            *action,
                            system_now(),
                        );
                        Some((*table, *action, resolved))
                    }
                    _ => None,
                };
                let gate = Gate {
                    connected: *self.connection.shown_state() == ConnectionState::Connected,
                    identity: &self.connection.identity,
                    context: self.connection.context.as_deref(),
                    exec: ExecGate {
                        kubectl_found: self.kubectl_found,
                        path_source: self.path_source.as_deref(),
                        kubeconfig: &self.kubeconfig_files,
                        settings: Some(&self.settings),
                    },
                    delete: delete.as_ref(),
                    edit: edit.as_ref(),
                    write: write.as_ref(),
                };
                if let Some((table, action, resolved)) = group {
                    self.protected.request_group(table, action, resolved, &gate);
                    return;
                }
                if let Command::ReviewCreate { draft } = &message.body {
                    let resolved = super::create_target::resolve(
                        self.kinds.kinds(),
                        self.context_namespace.as_deref(),
                        draft.as_str(),
                    );
                    self.protected.review_create(resolved, &gate);
                    self.pump_create();
                    return;
                }
                let tasks = self.protected.handle(&message.body, &gate);
                self.dispatch_protected(tasks);
                self.pump_group();
                self.pump_create();
            }
            return;
        }
        if is_port_forward_command(&message.body) {
            if outcome != CommandOutcome::Stale || is_port_forward_stop_command(&message.body) {
                let gate = Gate {
                    connected: *self.connection.shown_state() == ConnectionState::Connected,
                    identity: &self.connection.identity,
                    context: self.connection.context.as_deref(),
                    exec: ExecGate {
                        kubectl_found: self.kubectl_found,
                        path_source: self.path_source.as_deref(),
                        kubeconfig: &self.kubeconfig_files,
                        settings: Some(&self.settings),
                    },
                    delete: None,
                    edit: None,
                    write: None,
                };
                for task in self.forwards.handle(&message.body, &gate, &self.kinds) {
                    let _ = self.io.send(IoCommand::PortForward(task));
                }
            }
            return;
        }
        if detail_host_handles(&message.body, outcome) {
            for action in self.detail.handle(&message.body) {
                self.ask_detail(action);
            }
            self.sync_log_pods(system_now());
            self.dispatch_kinds();
            if matches!(
                message.body,
                Command::OpenDetail { .. } | Command::CloseDetail
            ) {
                let tasks = self.secret_values.navigated(self.detail.open_key());
                self.dispatch_secret_values(tasks);
                let actions = self.release.navigated(self.detail.open_key());
                self.dispatch_release(actions);
                if let Some(task) = self.rollout.navigated(self.detail.open_key()) {
                    let _ = self.io.send(IoCommand::Rollout(task));
                }
                if let Some(task) = self.argo_runs.navigated(self.detail.open_key()) {
                    let _ = self.io.send(IoCommand::ArgoRuns(task));
                }
                if let Some(task) = self.reach.navigated(self.detail.open_key()) {
                    let _ = self.io.send(IoCommand::Reach(task));
                }
                if let Some(task) = self.deletion.navigated(self.detail.open_key()) {
                    let _ = self.io.send(IoCommand::Deletion(task));
                }
                if let Some(task) = self.scaling.navigated(self.detail.open_key()) {
                    let _ = self.io.send(IoCommand::Scaling(task));
                }
            }
        }
    }

    /// Unchecks every row: they were checked to act as another identity.
    fn clear_checks(&mut self) {
        for table in [TableId::Pods, TableId::ExternalSecrets] {
            let checked = self.engine.checked(table);
            self.engine.uncheck(table, &checked);
        }
        self.kinds.uncheck(&self.kinds.checked());
    }

    /// Whether the open session waits for new credentials: what was confirmed goes on after.
    fn renews_credentials(&self) -> bool {
        self.session_open && self.connection.state != ConnectionState::Connected
    }

    /// Sends the next requests of the running group, or ends it: the objects accepted lose
    /// their check. Everything the I/O side said is read first: the end of the session or
    /// another identity may be waiting behind the last answer.
    fn pump_group(&mut self) {
        if !self.protected.group_runs() || !self.inputs.is_empty() {
            return;
        }
        if self.renews_credentials() && self.protected.group_sends() {
            return;
        }
        let gate = group_gate(&self.connection, self.session_open);
        let tasks = self.protected.pump_group(&gate);
        self.dispatch_protected(tasks);
        if let Some((table, keys)) = self.protected.take_group_accepted() {
            match table {
                TableId::Resources => self.kinds.uncheck(&keys),
                TableId::Pods | TableId::ExternalSecrets => self.engine.uncheck(table, &keys),
            }
        }
    }

    /// Sends the next request of the objects of a text, checked as the ones of a group.
    fn pump_create(&mut self) {
        if !self.protected.create_runs() || !self.inputs.is_empty() {
            return;
        }
        if self.renews_credentials() && self.protected.create_sends() {
            return;
        }
        let gate = group_gate(&self.connection, self.session_open);
        let tasks = self.protected.pump_create(&gate);
        self.dispatch_protected(tasks);
    }

    /// Sends confirmed protected actions to the I/O side.
    fn dispatch_protected(&mut self, tasks: Vec<ProtectedTask>) {
        for task in tasks {
            let defines = match &task {
                ProtectedTask::Delete { id, target } => {
                    defines_kinds(&target.group, &target.plural).then_some(*id)
                }
                ProtectedTask::Create {
                    id,
                    target,
                    dry_run: false,
                } => defines_kinds(&target.group, &target.plural).then_some(*id),
                _ => None,
            };
            self.defining.extend(defines);
            let _ = self.io.send(IoCommand::Protected(Box::new(task)));
        }
    }

    /// Sends the reads of the values of a Secret to the I/O side; a read without a
    /// connection fails at once with `protected.offline`.
    fn dispatch_secret_values(&mut self, tasks: Vec<SecretValuesTask>) {
        for task in tasks {
            if let SecretValuesTask::Read { id, .. } = &task
                && !self.session_open
            {
                let params = self
                    .connection
                    .context
                    .iter()
                    .map(|context| (kd_api::codes::param::CONTEXT.to_string(), context.clone()))
                    .collect();
                let result = SecretValuesResult::Failed {
                    code: Code::ProtectedOffline,
                    params,
                };
                self.secret_values
                    .apply(SecretValuesInput { id: *id, result });
                continue;
            }
            let _ = self.io.send(IoCommand::SecretValues(task));
        }
    }

    /// Reads or hides the content of the Helm release open in the detail. A hide stops
    /// something: it runs whatever its generation.
    fn handle_release(&mut self, message: &CommandMessage) {
        let stale = message.generation.context_gen != self.engine.context_gen();
        if stale && message.body != Command::HideRelease {
            return;
        }
        let gate = ReleaseGate {
            connected: self.reaches_cluster(),
            shown: matches!(&message.body, Command::ReadRelease { release, revision }
                if self.kinds.shows_revision(release, *revision)),
        };
        let actions = self.release.handle(&message.body, gate);
        self.dispatch_release(actions);
    }

    /// Sends the reads of the content of a Helm release to the I/O side.
    fn dispatch_release(&mut self, actions: Vec<crate::kinds::KindAction>) {
        for action in actions {
            let _ = self.io.send(IoCommand::Kinds(action));
        }
    }

    /// Asks which kinds the cluster serves again (outside a session nothing is asked: the next
    /// one starts with it).
    fn read_kinds(&self, why: WhyRead) {
        let _ = self.io.send(IoCommand::Kinds(KindAction::ReadKinds(why)));
    }

    /// Sends the actions of the generic browser to the I/O side (outside a session the
    /// I/O side drops them; the tables start again when the connection comes back).
    fn dispatch_kinds(&mut self) {
        for action in self.kinds.take_actions() {
            let _ = self.io.send(IoCommand::Kinds(action));
        }
    }

    /// [`EngineLoop::dispatch_detail`], but the YAML of an object of the generic browser goes to
    /// its own I/O.
    fn ask_detail(&mut self, action: DetailAction) {
        if self.session_open
            && let Some(kind_action) = self.kinds.yaml_action(&action, &self.engine)
        {
            let _ = self.io.send(IoCommand::Kinds(kind_action));
            return;
        }
        self.dispatch_detail(action);
    }

    /// Asks what waited for the session of another user, which is there or will not come.
    fn ask_waiting(&mut self) {
        for action in self.waiting.take().into_iter().flatten() {
            self.ask_detail(action);
        }
    }

    /// Sends a detail action to the I/O side; without a connection, answers at once
    /// with `detail.offline` (the YAML and the logs need the cluster).
    fn dispatch_detail(&mut self, action: DetailAction) {
        if self.session_open {
            let _ = self.io.send(IoCommand::Detail(action));
            return;
        }
        if let Some(waiting) = &mut self.waiting {
            match &action {
                DetailAction::FetchYaml { .. } | DetailAction::OpenStream(_) => {
                    waiting.push(action);
                    return;
                }
                DetailAction::CancelYaml => {
                    waiting.retain(|held| !matches!(held, DetailAction::FetchYaml { .. }));
                }
                DetailAction::CancelStream { stream } => waiting.retain(|held| {
                    !matches!(held, DetailAction::OpenStream(request) if request.stream == *stream)
                }),
            }
        }
        let offline = || (Code::DetailOffline, Params::new());
        let input = match action {
            DetailAction::FetchYaml { request, key } => {
                let (code, params) = offline();
                DetailInput::Yaml {
                    request,
                    key,
                    outcome: crate::detail::YamlOutcome::Failed { code, params },
                }
            }
            DetailAction::OpenStream(request) => {
                let (code, params) = offline();
                DetailInput::Stream {
                    stream: request.stream,
                    update: crate::detail::StreamUpdate::Failed { code, params },
                }
            }
            cancel @ (DetailAction::CancelYaml | DetailAction::CancelStream { .. }) => {
                // The I/O side may still run the request of a session that just ended.
                let _ = self.io.send(IoCommand::Detail(cancel));
                return;
            }
        };
        self.detail.apply(input);
    }

    /// Gives the log session of a workload the Pods the engine holds for it: the streams
    /// of the new ones are opened, those of the ones gone closed. Nothing is asked of
    /// the cluster to find them.
    fn sync_log_pods(&mut self, now: UnixMillis) {
        self.log_pods_at = now;
        let Some(target) = self.detail.workload_logs().cloned() else {
            return;
        };
        let pods = self.pods_to_read(&target);
        let mut actions = self.detail.take_actions();
        actions.extend(self.detail.sync_pods(pods, now));
        // Answered at once without a connection: what that asks for in turn (the other
        // streams closed) comes here.
        while !actions.is_empty() {
            for action in actions {
                self.dispatch_detail(action);
            }
            actions = self.detail.take_actions();
        }
    }

    /// The Pods of the workload `target`, as the engine holds them.
    fn pods_to_read(&self, target: &LogTarget) -> PodsNow {
        if !self.session_open && self.waiting.is_some() {
            return PodsNow::Unknown;
        }
        if !self.session_open {
            return PodsNow::Unreadable {
                code: Code::DetailOffline,
                params: Params::new(),
            };
        }
        let namespace = target.object.namespace.as_deref();
        match self.engine.state().freshness_for(Kind::Pod, namespace) {
            Freshness::Live | Freshness::PossiblyStale { .. } => {
                let pods = workload_pods::pods_of(self.engine.state(), &target.object);
                PodsNow::Listed(workload_pods::sources(&pods, &target.container))
            }
            Freshness::Forbidden { .. } => PodsNow::Unreadable {
                code: Code::RbacForbidden,
                params: params_of([
                    (param::VERB, Some("list".to_string())),
                    (param::RESOURCE, Some("pods".to_string())),
                    (param::NAMESPACE, namespace.map(str::to_string)),
                ]),
            },
            // The list has not come yet.
            _ => PodsNow::Unknown,
        }
    }

    /// Keeps what must survive a rebuild, and the namespaces of interest.
    fn remember(&mut self, message: &CommandMessage) {
        match &message.body {
            Command::SetFilter { table, .. } => {
                self.sticky
                    .insert((table_index(*table), 0), message.body.clone());
            }
            // The namespaces picked for every list (the token of the UI stays on them);
            // a kind watched namespace by namespace watches them first.
            Command::SetNamespace { table, namespace } => {
                self.sticky
                    .insert((table_index(*table), 1), message.body.clone());
                if *table == TableId::Pods {
                    self.picked_namespaces = namespace.iter().map(str::to_string).collect();
                    self.last_interest_at = None;
                }
            }
            Command::SetSort { table, .. } => {
                self.sticky
                    .insert((table_index(*table), 2), message.body.clone());
            }
            Command::SetView { table, .. } => {
                self.sticky
                    .insert((table_index(*table), 3), message.body.clone());
            }
            Command::Select { table, key } => {
                // After the namespace (1) and the view (3): a replayed selection must
                // be shown to apply.
                self.sticky
                    .insert((table_index(*table), 4), message.body.clone());
                if *table == TableId::Pods {
                    self.selected_namespaces.clear();
                    if let Some(namespace) = key.as_ref().and_then(|key| key.namespace.clone()) {
                        self.selected_namespaces.insert(namespace);
                    }
                    self.last_interest_at = None;
                }
            }
            Command::RequestChain { start } => {
                self.chain = Some(start.clone());
                if let Some(namespace) = &start.namespace {
                    self.selected_namespaces.insert(namespace.clone());
                }
                self.last_interest_at = None;
            }
            Command::SubscribeOverview { range } => self.overview = Some(*range),
            Command::UnsubscribeOverview => self.overview = None,
            Command::SubscribeIssues => self.issues = true,
            Command::UnsubscribeIssues => self.issues = false,
            Command::SubscribeChanges { query } => self.changes = Some(query.clone()),
            Command::UnsubscribeChanges => self.changes = None,
            _ => {}
        }
    }

    /// The session is over: what was read in it goes, and what still reads stops. Compare
    /// ends by itself ([`EngineLoop::end_compare`]).
    fn end_session(&mut self) {
        let tasks = self.secret_values.session_ended();
        self.dispatch_secret_values(tasks);
        let actions = self.release.session_ended();
        self.dispatch_release(actions);
        self.engine.detail_events_lost();
        self.incident.session_ended();
        self.stop_reads();
        self.reaching.clear();
        self.note_reach();
    }

    /// The reads of the open detail and of the pages in flight never answer: they are due again
    /// ([`EngineLoop::may_read`]).
    fn stop_reads(&mut self) {
        self.rollout.session_ended();
        self.argo_runs.session_ended();
        self.reach.session_ended();
        self.deletion.session_ended();
        self.scaling.session_ended();
        self.usage_history.session_ended();
        self.volume_usage.session_ended();
        self.volume_watch.session_ended();
        self.access.session_ended();
        self.talk.session_ended();
        self.sizing.session_ended();
        self.upgrade.session_ended();
        self.scans.session_ended();
        self.compliance.session_ended();
    }

    /// The session the two sides were read in is over: what still reads them stops.
    fn end_compare(&mut self) {
        let stopped = self.compare.session_ended();
        self.dispatch_compare(stopped);
    }

    fn dispatch_compare(&self, task: Option<CompareTask>) {
        if let Some(task) = task {
            let _ = self.io.send(IoCommand::Compare(task));
        }
    }

    /// Applies one input of the I/O side.
    fn apply_input(&mut self, input: EngineInput, now: UnixMillis) {
        match input {
            EngineInput::Cut(input) => self.apply_cut(*input, now),
            EngineInput::Delta(delta) => self.apply_delta(&delta, now),
            // One that starts again after a wake-up keeps its count until it says something.
            EngineInput::Watched(scope) => {
                // One that starts while the app is offline has reached nothing yet.
                let failed = if self.connection.unreachable {
                    LOST_AFTER
                } else {
                    0
                };
                self.engine.note_watched(&scope);
                self.reaching.entry(scope).or_insert(failed);
                self.note_reach();
            }
            EngineInput::Warnings(list) => self.engine.note_warnings(list, now),
            EngineInput::Unwatched {
                scope,
                refused_cluster_wide,
            } => {
                // Its list may never complete: the status no longer waits for it.
                self.lists.retain(|track| track.scope != scope);
                // Told at the end of the step: the watch that takes its place comes next.
                self.reaching.remove(&scope);
                self.engine.unwatch(&scope, refused_cluster_wide, now);
            }
            EngineInput::Connection(update) => self.apply_connection(update),
            EngineInput::Rebuild { store } => {
                self.end_session();
                self.end_compare();
                self.rebuild(store, now);
            }
            EngineInput::Notice { code, params } => {
                self.send_event(Event::Notice { code, params });
            }
            EngineInput::Kinds(input) => {
                let mut namespaces = false;
                if let crate::kinds::KindInput::Detail { outcome, .. } = &input {
                    if matches!(outcome, ObjectOutcome::Failed(code, _) if is_cut(*code)) {
                        self.cuts.note(Page::Object, now);
                    } else {
                        self.cuts.forget(Page::Object);
                    }
                }
                if let crate::kinds::KindInput::Feed { feed, table, .. } = &input {
                    namespaces = self.kinds.is_namespace_table(table);
                    self.note_rows(feed, now);
                }
                self.kinds.apply(input);
                self.note_external_secrets();
                if let Some(news) = self.kinds.take_object_news() {
                    self.note_rows(&news, now);
                }
                if namespaces {
                    let deleting = self.kinds.deleting_namespaces();
                    self.engine.note_deleting_namespaces(deleting);
                }
                if self.kinds.take_release_changed() {
                    let actions = self.release.changed();
                    self.dispatch_release(actions);
                }
            }
            EngineInput::DetailEvents { ask, read } => self.engine.apply_detail_events(&ask, read),
            EngineInput::Detail(input) => {
                // The news of a stream queued before this input comes first (a cut
                // after its last lines).
                self.apply_stream_news();
                // A Secret whose full GET was refused: the metadata the host holds.
                let input = match input {
                    DetailInput::Yaml {
                        request,
                        key,
                        outcome: crate::detail::YamlOutcome::SecretForbidden,
                    } => {
                        let outcome = crate::detail::held_secret::fallback(
                            self.engine.state(),
                            &self.kinds,
                            &key,
                        );
                        DetailInput::Yaml {
                            request,
                            key,
                            outcome,
                        }
                    }
                    input => input,
                };
                self.detail.apply(input);
            }
            EngineInput::ExecReady {
                kubectl_found,
                path_source,
            } => {
                self.kubectl_found = Some(kubectl_found);
                self.path_source = path_source;
            }
            EngineInput::Protected(input) => {
                if matches!(
                    input,
                    ProtectedInput::Write { .. } | ProtectedInput::Edit { .. }
                ) {
                    self.rollout.acted(now);
                    self.reach.acted(now);
                    self.deletion.acted(now);
                    self.scaling.acted(now);
                }
                if matches!(input, ProtectedInput::Delete { .. }) {
                    self.deletion.acted(now);
                }
                if matches!(
                    input,
                    ProtectedInput::Write { .. }
                        | ProtectedInput::Edit { .. }
                        | ProtectedInput::Delete { .. }
                ) {
                    self.compliance.acted();
                    self.cuts.forget(Page::Compliance);
                }
                let answered = match &input {
                    ProtectedInput::Delete { id, result } => {
                        Some((id, *result == DeleteResult::Requested))
                    }
                    ProtectedInput::Write { id, result } => {
                        Some((id, *result == EditResult::Accepted))
                    }
                    _ => None,
                };
                if let Some((id, accepted)) = answered
                    && self.defining.remove(id)
                    && accepted
                {
                    self.read_kinds(WhyRead::Changed);
                }
                self.protected.apply(input);
            }
            EngineInput::Rollout(input) => self.rollout.apply(input),
            EngineInput::ArgoRuns(input) => self.argo_runs.apply(input, now),
            EngineInput::Reach(input) => {
                if let Some(task) = self.reach.apply(input, self.engine.state(), now) {
                    let _ = self.io.send(IoCommand::Reach(task));
                }
            }
            EngineInput::Deletion(input) => self.deletion.apply(input, self.engine.state(), now),
            EngineInput::Scaling(input) => {
                let (state, kinds) = (self.engine.state(), self.kinds.kinds());
                if let Some(task) = self.scaling.apply(input, state, kinds, now) {
                    let _ = self.io.send(IoCommand::Scaling(task));
                }
            }
            EngineInput::UsageHistory(input) => self.usage_history.apply(input, now),
            EngineInput::VolumeUsage(input) => self.volume_usage.apply(input, now),
            EngineInput::VolumeWatch(input) => self.volume_watch.apply(input, now),
            EngineInput::Access(input) => self.access.apply(input, now),
            EngineInput::Talk(input) => self.talk.apply(input),
            EngineInput::Sizing(input) => self.sizing.apply(input, now),
            EngineInput::Upgrade(input) => self.upgrade.apply(input, now),
            EngineInput::Scans(input) => self.scans.apply(input, now),
            EngineInput::Compliance(input) => self.compliance.apply(input, now),
            EngineInput::Compare(input) => self.compare.apply(input, now),
            EngineInput::Incident(input) => self.incident.apply(input),
            EngineInput::SecretValues(input) => self.secret_values.apply(input),
            EngineInput::PortForward(input) => self.forwards.apply(input, now),
            EngineInput::ReleaseContent(input) => self.release.apply(input),
            EngineInput::Assistant(input) => {
                let held = Held {
                    engine: &self.engine,
                    kinds: &self.kinds,
                    context: self.connection.context.as_deref(),
                    connected: self.reaches_cluster(),
                    now,
                };
                self.assistant.apply(input, &held);
            }
            EngineInput::Overview(outcome) => {
                self.engine.apply_overview_reading(&outcome);
                if outcome.probe == kd_core::overview::Probe::Applications {
                    let moved = self.engine.applications_to_read();
                    if !moved.is_empty() {
                        let _ = self.io.send(IoCommand::Applications(moved));
                    }
                }
            }
            EngineInput::Application { key, result } => {
                self.engine
                    .apply_application(&key, result.as_ref().map_err(|code| *code));
            }
            EngineInput::Usage(reading) => self.engine.apply_usage_reading(&reading),
        }
    }

    /// Applies the log stream news waiting in its bounded channel; at most a few
    /// channels' worth per call, so that a fast stream never holds the thread (lines
    /// beyond the host ring are dropped there, oldest first).
    fn apply_stream_news(&mut self) {
        for _ in 0..STREAM_NEWS_IN_FLIGHT * 4 {
            let Ok((stream, update)) = self.stream_news.try_recv() else {
                return;
            };
            self.detail.apply(DetailInput::Stream { stream, update });
        }
    }

    /// Follows whether a watch reaches the cluster, from what it said last: an object, a list,
    /// a stream taken up again, or `error`.
    fn follow_reach(&mut self, scope: &Scope, error: Option<Code>) {
        match error {
            Some(code) if is_network_code(code) => {
                if let Some(failed) = self.reaching.get_mut(scope) {
                    *failed = failed.saturating_add(1);
                }
            }
            // The cluster answered.
            None | Some(Code::WatchThrottled | Code::WatchRelist) => {
                match self.reaching.get_mut(scope) {
                    Some(failed) => *failed = 0,
                    None => {
                        self.reaching.insert(scope.clone(), 0);
                    }
                }
            }
            Some(_) => {
                self.reaching.remove(scope);
            }
        }
        self.note_reach();
    }

    /// The app is offline while no watch reaches the cluster (rule L3 of
    /// `docs/behaviour.md`). The session and its watches go on.
    fn note_reach(&mut self) {
        let unreachable =
            !self.reaching.is_empty() && self.reaching.values().all(|failed| *failed >= LOST_AFTER);
        let lost = unreachable && !self.connection.unreachable;
        self.connection.unreachable = unreachable;
        if lost {
            // What they would answer now is that the network is away.
            self.stop_reads();
            let stopped = self.compare.connection_failed();
            self.dispatch_compare(stopped);
        }
    }

    /// Whether the cluster answers: there is a session, and a watch reaches it.
    fn reaches_cluster(&self) -> bool {
        self.session_open && !self.connection.unreachable
    }

    /// Whether a detail or a page may read now. Offline, a read that would replace what it
    /// `holds` waits for the network. One that replaces nothing goes, so that the app says why
    /// there is nothing.
    fn may_read(&self, holds: bool) -> bool {
        self.session_open && (!self.connection.unreachable || !holds)
    }

    /// The same for `page`. After a reading that the network cut, it waits a moment too: the
    /// watches do not say yet that the network is away.
    fn page_may_read(&self, page: Page, holds: bool, now: UnixMillis) -> bool {
        self.may_read(holds) && !(holds && self.cuts.holds_back(page, now))
    }

    /// Follows whether the cluster answers: once it does again, what the network cut is read.
    fn note_network(&mut self, connected: bool, now: UnixMillis) {
        self.kinds.set_reached(connected);
        let is_back = connected && !self.reached;
        self.reached = connected;
        if connected && (is_back || self.cuts.is_over(Page::Object, now)) {
            self.kinds.read_cut_again();
        }
        if is_back {
            self.cuts.clear();
        }
    }

    /// Applies what the network left of the reading of a page.
    fn apply_cut(&mut self, input: EngineInput, now: UnixMillis) {
        let Some(page) = Page::of(&input) else {
            return match input {
                EngineInput::Rollout(input) => self.rollout.cut(input, now),
                input => self.apply_input(input, now),
            };
        };
        // The network is there, and it is cut each time: what could be read is told, with why
        // the rest is not there.
        if self.reaches_cluster() && self.cuts.gives_up(page, now) {
            self.cuts.note(page, now);
            return self.apply_input(input, now);
        }
        let waited = match input {
            EngineInput::Access(input) => self.access.cut(input, now),
            EngineInput::Talk(input) => {
                let sees = crate::talk::Sees {
                    state: self.engine.state(),
                    kinds: &self.kinds,
                };
                self.talk.cut(input, sees)
            }
            EngineInput::Sizing(input) => self.sizing.cut(input, now),
            EngineInput::Upgrade(input) => self.upgrade.cut(input, now),
            EngineInput::Scans(input) => self.scans.cut(input, now),
            EngineInput::Compliance(input) => self.compliance.cut(input, now),
            _ => false,
        };
        if waited {
            self.cuts.note(page, now);
        }
    }

    /// Applies one watch delta and follows its list.
    fn apply_delta(&mut self, delta: &Delta, now: UnixMillis) {
        let scope = delta.scope();
        self.follow_reach(
            &scope,
            (delta.op == DeltaOp::WatchError).then(|| delta.error.unwrap_or(Code::WatchError)),
        );
        match delta.op {
            DeltaOp::InitStarted => {
                let expected =
                    cached_count(self.engine.state(), scope.kind, scope.namespace.as_deref());
                match self.lists.iter_mut().find(|track| track.scope == scope) {
                    Some(track) => {
                        track.done = false;
                        track.expected = expected;
                    }
                    None => self.lists.push(ListTrack {
                        scope: scope.clone(),
                        expected,
                        done: false,
                    }),
                }
            }
            DeltaOp::InitDone => {
                if let Some(track) = self.lists.iter_mut().find(|track| track.scope == scope) {
                    track.done = true;
                }
            }
            DeltaOp::WatchError => {
                let code = delta.error.unwrap_or(Code::WatchError);
                self.record_error(now, code, Some(scope.kind), scope.namespace.clone());
            }
            _ => {}
        }
        if delta.kind == Kind::Secret {
            let tasks = self.secret_values.secret_delta(delta);
            self.dispatch_secret_values(tasks);
        }
        self.engine.apply_delta(delta, now);
        if delta.kind == Kind::Secret && delta.op == DeltaOp::InitDone {
            let engine = &self.engine;
            let tasks = self
                .secret_values
                .engine_swept(|key| engine.state().secrets.contains_key(key));
            self.dispatch_secret_values(tasks);
        }
    }

    /// The rows say what changed: what was read of these objects goes, or is read again.
    fn note_rows(&mut self, feed: &KindFeed, now: UnixMillis) {
        let tasks = self.secret_values.kind_feed(feed);
        self.dispatch_secret_values(tasks);
        self.rollout.kind_feed(feed);
        self.reach.kind_feed(feed, now);
        self.deletion.kind_feed(feed, now);
        self.scaling.kind_feed(feed, now);
    }

    /// Updates the connection status and tells the UI.
    fn apply_connection(&mut self, update: ConnectionUpdate) {
        let event = match update {
            ConnectionUpdate::Context {
                name,
                kubeconfig_files,
            } => {
                self.connection.context = Some(name);
                self.kubeconfig_files = kubeconfig_files;
                None
            }
            ConnectionUpdate::Namespace(namespace) => {
                self.context_namespace = namespace;
                None
            }
            ConnectionUpdate::State(state) => {
                if state == self.connection.state {
                    return;
                }
                let open = match &state {
                    ConnectionState::Connected => true,
                    ConnectionState::Connecting { .. } | ConnectionState::Interactive { .. } => {
                        self.session_open
                    }
                    ConnectionState::Offline
                    | ConnectionState::Starting
                    | ConnectionState::AwaitingApproval { .. }
                    | ConnectionState::Failed { .. } => false,
                };
                if self.session_open && !open {
                    self.end_session();
                }
                self.session_open = open;
                if state == ConnectionState::Starting {
                    // Not before: the open cluster can get new credentials while the other one
                    // is still being read.
                    self.end_compare();
                    // A new session: its watches send their own limits again (the
                    // limits of the last one could never be withdrawn).
                    self.connection.limits.clear();
                }
                if let ConnectionState::Failed { failure } = &state {
                    self.record_error(system_now(), failure.code, None, None);
                    let stopped = self.compare.connection_failed();
                    self.dispatch_compare(stopped);
                }
                if !matches!(state, ConnectionState::AwaitingApproval { .. }) {
                    self.connection.approval = None;
                }
                self.connection.state = state.clone();
                self.kinds.set_connected(self.session_open);
                self.dispatch_kinds();
                if !matches!(
                    state,
                    ConnectionState::Starting | ConnectionState::Connecting { .. }
                ) {
                    self.ask_waiting();
                }
                Some(ConnectionEvent::StateChanged { state })
            }
            ConnectionUpdate::Approval(request) => {
                self.connection.approval = request.clone();
                request.map(|request| ConnectionEvent::ApprovalRequested { request })
            }
            ConnectionUpdate::Identity(identity) => {
                let previous = self.connection.identity.user();
                if previous.is_some() && previous != identity.user() {
                    self.clear_checks();
                    self.kinds.forget_rows();
                }
                self.connection.identity = identity.clone();
                self.signed_in = true;
                Some(ConnectionEvent::IdentityChecked { identity })
            }
            ConnectionUpdate::Limit(limit) => {
                let same = |known: &AccessLimit| {
                    known.kind == limit.kind
                        && LimitSort::of(&known.reason) == LimitSort::of(&limit.reason)
                };
                if self.connection.limits.contains(&limit) {
                    return;
                }
                self.connection.limits.retain(|known| !same(known));
                self.connection.limits.push(limit.clone());
                Some(ConnectionEvent::AccessLimited { limit })
            }
            ConnectionUpdate::Unlimited(kind, sort) => {
                self.connection
                    .limits
                    .retain(|known| known.kind != kind || LimitSort::of(&known.reason) != sort);
                None
            }
            ConnectionUpdate::ServerVersion(version) => {
                self.connection.server_version = Some(version);
                None
            }
            ConnectionUpdate::EsoApi(state) => {
                self.connection.eso_api = Some(state);
                self.note_external_secrets();
                None
            }
            ConnectionUpdate::EsoRelease(release) => {
                self.connection.eso_release = Some(release);
                None
            }
            ConnectionUpdate::TlsVerificationDisabled(disabled) => {
                self.connection.tls_verification_disabled = disabled;
                None
            }
            ConnectionUpdate::LoginInTerminal(outcome) => {
                Some(ConnectionEvent::LoginInTerminal { outcome })
            }
        };
        // At once, not at the next request: a connection that comes back, or an identity
        // that changes twice, must not let a group go on.
        self.protected
            .watch_group(&group_gate(&self.connection, self.session_open));
        if let Some(change) = event {
            self.send_event(Event::Connection { change });
        }
    }

    /// Tells the engine whether the cluster has External Secrets. What the connection found is
    /// old once they are installed: the kinds are read again then.
    fn note_external_secrets(&mut self) {
        let kinds = self.kinds.kinds();
        let found = |kind: Kind| kinds.by_kind(kind).is_some();
        let installed = found(Kind::ExternalSecret);
        let absent = self.connection.eso_api == Some(EsoApiState::Absent) && !installed;
        // An installation may leave a kind of store out.
        let stores = [Kind::SecretStore, Kind::ClusterSecretStore]
            .map(|kind| (kind, found(kind) || !installed));
        self.engine.note_served(Kind::ExternalSecret, !absent);
        for (kind, served) in stores {
            self.engine.note_served(kind, served);
        }
    }

    /// Replaces the engine with one on `store`, keeping the UI handles, the filters,
    /// sorts, selections, the requested chain, the overview subscription and which object the
    /// detail shows. The seats of the Nodes, the usage of the last hour, the YAML and the logs
    /// of the detail go on too, but for another user ([`EngineLoop::forget_user`]).
    fn rebuild(&mut self, store: Option<PathBuf>, now: UnixMillis) {
        // The previous engine writes its last batch first: the new engine then
        // publishes last, so the views never go back to the previous partition.
        self.engine.publish(now);
        // Taken before the store opens: the eviction may be working on this partition.
        let claim = super::eviction::claim(store.as_deref());
        let config = EngineConfig {
            store_path: store,
            event_capacity: self.event_capacity.max(1),
        };
        let next_gen = self.context_gen + 1;
        let mut engine = match Engine::with_channels(config, &self.channels, next_gen, now) {
            Ok(engine) => engine,
            Err(error) => {
                tracing::warn!(error = %error, "the engine could not move to its partition");
                return;
            }
        };
        // The first decision says who the user is; a later one that it is somebody else.
        let another_user = self.signed_in;
        // The seats of the Nodes, the readings of the CPU and memory used and the issues
        // resolved today belong to the context, not to the partition.
        let (fleet, usage, issues) = if another_user {
            Default::default()
        } else {
            (
                self.engine.take_fleet(),
                self.engine.take_usage(),
                self.engine.issue_memory(),
            )
        };
        // Before the snapshot: loading it drops the Pods the partition does not hold.
        engine.restore_fleet(fleet);
        if let Err(error) = engine.load_snapshot(now) {
            tracing::warn!(error = %error, "the partition snapshot could not be read");
        }
        // Over the rows it built.
        engine.restore_usage(usage);
        engine.restore_issue_memory(issues);
        // Asked of the engine that held it: the new one knows no object of a generic table.
        let detail = self
            .detail
            .open_key()
            .filter(|key| !self.kinds.answers_detail(key, &self.engine))
            .cloned();
        self.engine = engine;
        self.note_external_secrets();
        self.claim = claim;
        self.store_check.rearm(now);
        self.news.learn_again();
        self.context_gen = next_gen;
        self.lists.clear();
        let generation = Generation {
            context_gen: next_gen,
            view_gen: 0,
        };
        let replayed: Vec<Command> = self
            .sticky
            .values()
            .cloned()
            .chain(
                self.chain
                    .clone()
                    .map(|start| Command::RequestChain { start }),
            )
            .chain(detail.map(|key| Command::OpenDetail { key }))
            .chain(
                self.overview
                    .map(|range| Command::SubscribeOverview { range }),
            )
            .chain(self.issues.then_some(Command::SubscribeIssues))
            .chain(
                self.changes
                    .clone()
                    .map(|query| Command::SubscribeChanges { query }),
            )
            .collect();
        for body in replayed {
            self.engine
                .handle_command(&CommandMessage { generation, body });
        }
        if another_user {
            self.forget_user();
        }
    }

    /// Another user signed in: what was read for a page or for the detail was read with the
    /// rights of the one before. The UI asks again, as at each new engine.
    fn forget_user(&mut self) {
        for action in self.detail.cancel_all() {
            self.dispatch_detail(action);
        }
        self.waiting = Some(Vec::new());
        self.defining.clear();
        self.clear_checks();
        self.kinds.forget_rows();
        self.rollout.forget();
        self.argo_runs.forget();
        self.reach.forget();
        self.deletion.forget();
        self.scaling.forget();
        self.usage_history.forget();
        self.volume_usage.forget();
        self.volume_watch.forget();
        self.access.forget();
        self.talk.forget();
        self.sizing.forget();
        self.upgrade.forget();
        self.scans.forget();
        self.compliance.forget();
        self.compare.forget();
        self.incident.forget();
        self.kinds
            .set_volumes(kd_core::resources::VolumesSeen::default());
        self.kinds.set_node_meters(self.engine.node_meters());
    }

    /// Sends the namespaces of interest to the I/O side when they changed.
    fn update_interest(&mut self, now: UnixMillis) {
        if !is_due(self.last_interest_at, now, INTEREST_INTERVAL_MS) {
            return;
        }
        self.last_interest_at = Some(now);
        let mut namespaces: BTreeSet<String> = self
            .engine
            .state()
            .external_secrets
            .keys()
            .filter_map(|key| key.namespace.clone())
            .collect();
        namespaces.extend(self.selected_namespaces.iter().cloned());
        // Where the releases of Helm are listed when every namespace is refused.
        self.kinds.set_followed(
            self.lists
                .iter()
                .filter(|track| track.scope.kind == Kind::Secret)
                .filter_map(|track| track.scope.namespace.clone())
                .collect(),
        );
        let interest = Interest {
            namespaces,
            picked: self.picked_namespaces.clone(),
        };
        if interest != self.interest {
            self.interest = interest.clone();
            let _ = self.io.send(IoCommand::Interest(interest));
        }
    }

    /// Sends an event tagged with the current generation; dropped when the channel is
    /// full (the status keeps the connection state).
    fn send_event(&mut self, body: Event) {
        let message = Envelope {
            generation: self.engine.generation(),
            body,
        };
        if !self.channels.try_send_event(message) {
            tracing::debug!("event channel full: a connection event is only in the status");
        }
    }

    /// Records an error for the diagnostic list.
    fn record_error(
        &mut self,
        at: UnixMillis,
        code: Code,
        kind: Option<Kind>,
        namespace: Option<String>,
    ) {
        self.errors.push_back(RecentError {
            at,
            code,
            kind,
            namespace,
        });
        while self.errors.len() > MAX_RECENT_ERRORS {
            self.errors.pop_front();
        }
    }

    /// Loading while the connection is being made or a list runs; live otherwise (an
    /// offline or failed host shows its cache and loads nothing).
    fn phase(&self) -> HostPhase {
        match &self.connection.state {
            ConnectionState::Offline | ConnectionState::Failed { .. } => HostPhase::Live,
            ConnectionState::Connected
                if !self.lists.is_empty() && self.lists.iter().all(|track| track.done) =>
            {
                HostPhase::Live
            }
            _ => HostPhase::Loading,
        }
    }

    /// The progress of each list.
    fn list_progress(&self) -> Vec<ListProgress> {
        self.lists
            .iter()
            .map(|track| {
                let received = if track.done {
                    cached_count(
                        self.engine.state(),
                        track.scope.kind,
                        track.scope.namespace.as_deref(),
                    )
                } else {
                    self.engine.list_progress(&track.scope).unwrap_or(0)
                };
                ListProgress {
                    kind: track.scope.kind,
                    namespace: track.scope.namespace.clone(),
                    received,
                    expected: if track.done {
                        received
                    } else {
                        track.expected.max(received)
                    },
                    done: track.done,
                }
            })
            .collect()
    }

    /// Writes the status; returns whether anything but `now` changed.
    fn write_status(&mut self, now: UnixMillis, phase: HostPhase) -> bool {
        let state = self.engine.state();
        let mut status = HostStatus {
            status_gen: 0,
            now: 0,
            phase,
            lists: self.list_progress(),
            channel_overflows: self.engine.channel_overflows(),
            connection: self.connection.clone(),
            objects: object_counts(state),
            scopes: scope_states(state),
            errors: self.errors.iter().cloned().collect(),
            forwards: self.forwards.forwards().to_vec(),
            saved_forwards: self.forwards.saved(),
        };
        let changed = self.last_status.as_ref() != Some(&status);
        if changed {
            self.status_gen += 1;
            self.last_status = Some(status.clone());
        }
        status.status_gen = self.status_gen;
        status.now = now;
        match self.status.lock() {
            Ok(mut shared) => *shared = status,
            Err(poisoned) => *poisoned.into_inner() = status,
        }
        changed
    }
}

/// Whether the objects of `plural` in `group` make the cluster serve kinds.
fn defines_kinds(group: &str, plural: &str) -> bool {
    matches!(
        (group, plural),
        ("apiextensions.k8s.io", "customresourcedefinitions")
            | ("templates.gatekeeper.sh", "constrainttemplates")
            | ("apiregistration.k8s.io", "apiservices")
    )
}

/// A stable index of a table, for the sticky commands.
fn table_index(table: TableId) -> u8 {
    match table {
        TableId::Pods => 0,
        TableId::ExternalSecrets => 1,
        TableId::Resources => 2,
    }
}

/// What decides whether a running group may go on, and whether a lost port-forward may run
/// again. No action of a group runs kubectl, and a forward that ran found it.
fn group_gate(connection: &ConnectionStatus, connected: bool) -> Gate<'_> {
    Gate {
        connected,
        identity: &connection.identity,
        context: connection.context.as_deref(),
        exec: ExecGate {
            kubectl_found: None,
            path_source: None,
            kubeconfig: &[],
            settings: None,
        },
        delete: None,
        edit: None,
        write: None,
    }
}

/// Detects a wall-clock jump against the monotonic clock: the system slept,
/// or its clock was changed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WakeDetector {
    wall: UnixMillis,
    monotonic: Instant,
}

impl WakeDetector {
    /// A detector that starts now.
    pub(crate) fn new(wall: UnixMillis, monotonic: Instant) -> Self {
        WakeDetector { wall, monotonic }
    }

    /// Checks at most every [`WAKE_CHECK_INTERVAL`]; returns whether the wall clock
    /// moved more than [`WAKE_JUMP_MS`] away from the monotonic clock since the last
    /// check.
    pub(crate) fn check(&mut self, wall: UnixMillis, monotonic: Instant) -> bool {
        let elapsed = monotonic.saturating_duration_since(self.monotonic);
        if elapsed < WAKE_CHECK_INTERVAL {
            return false;
        }
        let monotonic_ms = i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX);
        let wall_ms = wall - self.wall;
        self.wall = wall;
        self.monotonic = monotonic;
        (wall_ms - monotonic_ms).abs() > WAKE_JUMP_MS
    }
}

#[cfg(test)]
mod tests {
    use crossbeam_channel::unbounded;
    use kd_api::compare::CompareRequest;
    use kd_api::connection::{AccessLimitReason, ConnectionFailure, IdentityStatus};
    use kd_api::detail::DetailPresence;
    use kd_api::group::{GroupAction, GroupEnd, GroupReport};
    use kd_api::resources::{KindList, ResourceId, ResourceKind};
    use kd_api::view::CheckChange;
    use kd_core::live::TransportError;
    use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;

    /// An engine loop that is connected, without its threads: its I/O commands are
    /// read from the returned receiver.
    fn connected_loop() -> (EngineLoop, mpsc::UnboundedReceiver<IoCommand>) {
        let (mut engine_loop, io_commands) = loop_of(Some("dev"));
        engine_loop.apply_input(connection(ConnectionState::Connected), system_now());
        (engine_loop, io_commands)
    }

    /// An engine loop that starts for `context` (`None`: it could not be read).
    fn loop_of(context: Option<&str>) -> (EngineLoop, mpsc::UnboundedReceiver<IoCommand>) {
        let now = system_now();
        let channels = EngineChannels::new(64);
        let config = EngineConfig {
            store_path: None,
            event_capacity: 64,
        };
        let engine = Engine::with_channels(config, &channels, 1, now).expect("engine");
        let (_control_sender, control) = unbounded();
        let (_input_sender, inputs) = unbounded();
        let (io, io_commands) = mpsc::unbounded_channel();
        let (_news_sender, stream_news) = mpsc::channel(STREAM_NEWS_IN_FLIGHT);
        let engine_loop = EngineLoop::new(LoopParts {
            engine,
            channels,
            control,
            inputs,
            stream_news,
            io,
            status: Arc::new(Mutex::new(HostStatus::default())),
            waker: None,
            tick_ms: 10,
            event_capacity: 64,
            context: context.map(str::to_string),
            kubeconfig_files: Vec::new(),
            settings: Settings::default(),
            claim: None,
            palette: crate::palette::PaletteCell::new(),
            assistant_jobs: mpsc::unbounded_channel().0,
            preferences: None,
            key_store: Arc::new(crate::assistant::MemoryKeyStore::default()),
            notifier: None,
            saved_forwards: SavedForwards::default(),
        });
        (engine_loop, io_commands)
    }

    fn connection(state: ConnectionState) -> EngineInput {
        EngineInput::Connection(ConnectionUpdate::State(state))
    }

    /// The plugin runs again: the credentials are being renewed.
    fn renewing() -> ConnectionState {
        ConnectionState::Connecting {
            plugin: Some("aws".to_string()),
            stderr_tail: Vec::new(),
        }
    }

    fn failed() -> ConnectionState {
        ConnectionState::Failed {
            failure: ConnectionFailure::new(Code::AuthPluginTimeout, Params::new()),
        }
    }

    fn signed_in(user: &str) -> EngineInput {
        EngineInput::Connection(ConnectionUpdate::Identity(IdentityStatus::Confirmed {
            user: user.to_string(),
            groups: Vec::new(),
        }))
    }

    /// The Pods `api-1` to `api-<count>` of `payments`, as their watch gives them.
    fn hold_pods(engine_loop: &mut EngineLoop, count: usize, now: UnixMillis) {
        for seq in 1..=count {
            let delta: Delta = serde_json::from_str(&format!(
                r#"{{"seq":{seq},"at_ms":{now},"kind":"Pod","op":"applied","object":
                    {{"metadata":{{"name":"api-{seq}","namespace":"payments",
                    "uid":"00000000-0000-0000-0000-00000000000{seq}"}},
                    "spec":{{}},"status":{{"phase":"Running"}}}}}}"#
            ))
            .expect("a delta");
            engine_loop.apply_input(EngineInput::Delta(delta), now);
        }
    }

    /// What the UI receives of one step.
    fn events_of(engine_loop: &mut EngineLoop, now: UnixMillis) -> Vec<Event> {
        engine_loop.step(now);
        let events = engine_loop.channels.ui_handles().events;
        events.try_iter().map(|message| message.body).collect()
    }

    /// jane confirms the delete of six Pods; the numbers of the four requests sent.
    fn confirmed_group(
        engine_loop: &mut EngineLoop,
        io: &mut mpsc::UnboundedReceiver<IoCommand>,
        now: UnixMillis,
    ) -> (u64, Vec<u64>) {
        engine_loop.apply_input(signed_in("jane"), now);
        hold_pods(engine_loop, 6, now);
        let generation = engine_loop.engine.generation();
        ui(
            engine_loop,
            generation,
            Command::CheckRows {
                table: TableId::Pods,
                serial: 1,
                change: CheckChange::Shown { checked: true },
            },
        );
        ui(
            engine_loop,
            generation,
            Command::RequestGroupAction {
                table: TableId::Pods,
                action: GroupAction::Delete,
            },
        );
        let confirmation = events_of(engine_loop, now)
            .into_iter()
            .find_map(|event| match event {
                Event::GroupConfirmationRequired { confirmation } => Some(confirmation),
                _ => None,
            })
            .expect("a popup");
        assert_eq!(confirmation.objects.len(), 6);
        assert_eq!(confirmation.context, "dev");
        assert!(deletes(io).is_empty());
        let request = confirmation.request;
        ui(
            engine_loop,
            generation,
            Command::ConfirmGroupAction { request },
        );
        let sent = deletes(io);
        assert_eq!(sent.len(), 4);
        (request, sent)
    }

    /// The numbers of the deletes sent since the last call.
    fn deletes(io: &mut mpsc::UnboundedReceiver<IoCommand>) -> Vec<u64> {
        let mut ids = Vec::new();
        while let Ok(command) = io.try_recv() {
            if let IoCommand::Protected(task) = command
                && let ProtectedTask::Delete { id, .. } = *task
            {
                ids.push(id);
            }
        }
        ids
    }

    /// The cluster accepts the deletes `ids`.
    fn accept(engine_loop: &mut EngineLoop, ids: Vec<u64>, now: UnixMillis) {
        for id in ids {
            let result = DeleteResult::Requested;
            engine_loop.apply_input(
                EngineInput::Protected(ProtectedInput::Delete { id, result }),
                now,
            );
        }
    }

    /// The report of the group, if it ends in this step.
    fn group_report(engine_loop: &mut EngineLoop, now: UnixMillis) -> Option<GroupReport> {
        events_of(engine_loop, now)
            .into_iter()
            .find_map(|event| match event {
                Event::GroupFinished { report } => Some(*report),
                _ => None,
            })
    }

    fn ui(engine_loop: &mut EngineLoop, generation: Generation, body: Command) {
        engine_loop.handle(HostCommand::Ui(CommandMessage { generation, body }));
    }

    fn detail_actions(io: &mut mpsc::UnboundedReceiver<IoCommand>) -> Vec<DetailAction> {
        let mut actions = Vec::new();
        while let Ok(command) = io.try_recv() {
            if let IoCommand::Detail(action) = command {
                actions.push(action);
            }
        }
        actions
    }

    #[test]
    fn stop_commands_sent_before_a_rebuild_still_stop_the_detail() {
        let (mut engine_loop, mut io) = connected_loop();
        let before = engine_loop.engine.generation();
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        ui(
            &mut engine_loop,
            before,
            Command::OpenDetail { key: pod.clone() },
        );
        ui(
            &mut engine_loop,
            before,
            Command::StartLogs {
                object: pod.clone(),
                container: "app".to_string(),
                previous: false,
                follow: true,
            },
        );
        ui(
            &mut engine_loop,
            before,
            Command::RequestYaml { key: pod.clone() },
        );
        let started = detail_actions(&mut io);
        assert!(
            started
                .iter()
                .any(|action| matches!(action, DetailAction::OpenStream(_))),
            "{started:?}"
        );

        // The identity sub-partition is decided: the engine is rebuilt and the open
        // detail goes on.
        engine_loop.apply_input(EngineInput::Rebuild { store: None }, system_now());
        assert_ne!(
            engine_loop.engine.generation().context_gen,
            before.context_gen
        );
        assert_eq!(engine_loop.engine.detail_key(), Some(&pod));

        // A command of the previous generation that starts something is stale.
        ui(&mut engine_loop, before, Command::ResumeLogs);
        ui(
            &mut engine_loop,
            before,
            Command::RequestYaml { key: pod.clone() },
        );
        assert!(detail_actions(&mut io).is_empty());

        // `PauseLogs` and `CloseDetail` of the previous generation still stop.
        ui(&mut engine_loop, before, Command::PauseLogs);
        assert!(matches!(
            detail_actions(&mut io).as_slice(),
            [DetailAction::CancelStream { .. }]
        ));
        ui(&mut engine_loop, before, Command::CloseDetail);
        assert_eq!(detail_actions(&mut io), [DetailAction::CancelYaml]);
        assert_eq!(engine_loop.detail.open_key(), None);
        assert_eq!(engine_loop.engine.detail_key(), None);

        // The UI asks again with the new generation: everything starts again.
        let after = engine_loop.engine.generation();
        ui(
            &mut engine_loop,
            after,
            Command::OpenDetail { key: pod.clone() },
        );
        ui(
            &mut engine_loop,
            after,
            Command::StartLogs {
                object: pod.clone(),
                container: "app".to_string(),
                previous: false,
                follow: true,
            },
        );
        let again = detail_actions(&mut io);
        let target = LogTarget {
            object: pod.clone(),
            container: "app".to_string(),
            previous: false,
        };
        assert!(
            again.iter().any(
                |action| matches!(action, DetailAction::OpenStream(request) if request.target == target)
            ),
            "{again:?}"
        );
        assert_eq!(engine_loop.engine.detail_key(), Some(&pod));
        ui(&mut engine_loop, before, Command::StopLogs);
        assert!(matches!(
            detail_actions(&mut io).as_slice(),
            [DetailAction::CancelStream { .. }]
        ));
    }

    #[test]
    fn the_seats_of_the_nodes_survive_a_rebuild() {
        use kd_api::fleet::{FleetSnapshot, NodeAllocatable};
        use kd_core::model::Delta;
        use kd_core::overview::{NodeFacts, NodeRow, Probe, ProbeOutcome, ProbeResult, ProbeValue};

        let (mut engine_loop, _io) = connected_loop();
        let cell = engine_loop.channels.ui_handles().fleet;
        cell.set_wanted(true);
        let mut now = system_now();
        let list_pods = |engine_loop: &mut EngineLoop, now: UnixMillis| {
            let object = r#"{"metadata":{"name":"api-0","namespace":"payments",
                "uid":"00000000-0000-0000-0000-000000000001"},
                "spec":{"nodeName":"node-2"},"status":{"phase":"Running"}}"#;
            let deltas = [
                ("init_started", "null"),
                ("init_applied", object),
                ("init_done", "null"),
            ];
            for (seq, (op, object)) in (1..).zip(deltas) {
                let delta: Delta = serde_json::from_str(&format!(
                    r#"{{"seq":{seq},"at_ms":{now},"kind":"Pod","op":"{op}","object":{object}}}"#
                ))
                .expect("a delta");
                engine_loop.apply_input(EngineInput::Delta(delta), now);
            }
        };
        let shown = |fleet: &FleetSnapshot| -> Vec<Option<(String, u16)>> {
            fleet
                .seats
                .iter()
                .map(|seat| seat.as_ref().map(|node| (node.name.to_string(), node.pods)))
                .collect()
        };
        let node = |name: &str| NodeRow {
            name: name.to_string(),
            ready: true,
            cordoned: false,
            facts: Some(NodeFacts {
                zone: None,
                created_at: None,
                allocatable: NodeAllocatable::default(),
            }),
        };
        engine_loop.apply_input(
            EngineInput::Overview(ProbeOutcome {
                probe: Probe::Nodes,
                at: now,
                result: ProbeResult::Ready {
                    value: ProbeValue::Nodes {
                        counts: Default::default(),
                        rows: vec![node("node-1"), node("node-2")],
                    },
                    truncated: false,
                },
            }),
            now,
        );
        list_pods(&mut engine_loop, now);
        engine_loop.step(now);
        let before = cell.load();
        let seats = |pods| {
            vec![
                Some(("node-1".to_string(), 0)),
                Some(("node-2".to_string(), pods)),
            ]
        };
        assert_eq!(shown(&before), seats(1));

        // The identity is confirmed: the new partition holds no Pod yet.
        now += 2_000;
        engine_loop.apply_input(EngineInput::Rebuild { store: None }, now);
        engine_loop.step(now);
        let rebuilt = cell.load();
        assert_eq!(rebuilt.epoch, before.epoch);
        assert!(rebuilt.revision > before.revision);
        assert_eq!(shown(&rebuilt), seats(0));

        now += 2_000;
        list_pods(&mut engine_loop, now);
        engine_loop.step(now);
        let listed = cell.load();
        assert_eq!((listed.epoch, shown(&listed)), (before.epoch, seats(1)));
    }

    /// The connection is lost and back between two requests of a group: the group stops
    /// there, the rest is never sent, and only the accepted rows lose their check.
    #[test]
    fn a_group_does_not_survive_a_lost_connection() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        let (_, sent) = confirmed_group(&mut engine_loop, &mut io, now);
        engine_loop.apply_input(connection(ConnectionState::Starting), now);
        engine_loop.apply_input(connection(ConnectionState::Connected), now);
        accept(&mut engine_loop, sent, now);
        let report = group_report(&mut engine_loop, now + 1_000).expect("a report");
        assert_eq!((report.accepted, report.end), (4, GroupEnd::Disconnected));
        assert_eq!(report.not_sent.len(), 2);
        assert!(deletes(&mut io).is_empty());
        assert_eq!(engine_loop.engine.checked(TableId::Pods), report.not_sent);
        let shown = engine_loop.channels.ui_handles().pods.load();
        assert_eq!(shown.checks.keys.size(), 2);

        // The rows were checked to act as jane.
        engine_loop.apply_input(signed_in("john"), now);
        assert!(engine_loop.engine.checked(TableId::Pods).is_empty());
    }

    /// New credentials do not end the session: the group sends nothing while they are
    /// renewed, then goes on.
    #[test]
    fn a_group_goes_on_after_its_credentials_are_renewed() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        let (_, sent) = confirmed_group(&mut engine_loop, &mut io, now);
        engine_loop.apply_input(connection(renewing()), now);
        accept(&mut engine_loop, sent, now);
        assert_eq!(group_report(&mut engine_loop, now + 1_000), None);
        assert!(deletes(&mut io).is_empty());

        engine_loop.apply_input(connection(ConnectionState::Connected), now);
        assert_eq!(group_report(&mut engine_loop, now + 2_000), None);
        let rest = deletes(&mut io);
        assert_eq!(rest.len(), 2);
        accept(&mut engine_loop, rest, now);
        let report = group_report(&mut engine_loop, now + 3_000).expect("a report");
        assert_eq!((report.accepted, report.end), (6, GroupEnd::Done));
    }

    /// A login can take minutes: "Arrêter" does not wait for it.
    #[test]
    fn a_group_can_be_stopped_while_its_credentials_are_renewed() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        let (request, sent) = confirmed_group(&mut engine_loop, &mut io, now);
        let generation = engine_loop.engine.generation();
        engine_loop.apply_input(connection(renewing()), now);
        accept(&mut engine_loop, sent, now);
        ui(
            &mut engine_loop,
            generation,
            Command::StopGroupAction { request },
        );
        let report = group_report(&mut engine_loop, now + 1_000).expect("a report");
        assert_eq!((report.accepted, report.end), (4, GroupEnd::Stopped));
        assert_eq!(report.not_sent.len(), 2);
        assert!(deletes(&mut io).is_empty());
    }

    /// The credentials could not be renewed: this is a lost connection.
    #[test]
    fn a_group_ends_when_its_credentials_cannot_be_renewed() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        let (_, sent) = confirmed_group(&mut engine_loop, &mut io, now);
        engine_loop.apply_input(connection(renewing()), now);
        engine_loop.apply_input(connection(failed()), now);
        engine_loop.apply_input(connection(renewing()), now);
        engine_loop.apply_input(connection(ConnectionState::Connected), now);
        accept(&mut engine_loop, sent, now);
        let report = group_report(&mut engine_loop, now + 1_000).expect("a report");
        assert_eq!((report.accepted, report.end), (4, GroupEnd::Disconnected));
        assert!(deletes(&mut io).is_empty());
    }

    /// The numbers of the creations sent since the last call, dry runs or not.
    fn creations(io: &mut mpsc::UnboundedReceiver<IoCommand>) -> Vec<u64> {
        let mut ids = Vec::new();
        while let Ok(command) = io.try_recv() {
            if let IoCommand::Protected(task) = command
                && let ProtectedTask::Create { id, .. } = *task
            {
                ids.push(id);
            }
        }
        ids
    }

    /// The objects of a text wait for the new credentials like those of a group: between two
    /// dry runs, then between two objects.
    #[test]
    fn a_creation_goes_on_after_its_credentials_are_renewed() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        engine_loop.apply_input(signed_in("jane"), now);
        let generation = engine_loop.engine.generation();
        let config_map =
            |name: &str| format!("apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {name}\n");
        let text = format!("{}---\n{}", config_map("one"), config_map("two"));
        let draft = kd_api::edit::EditDraft::new(text);
        ui(
            &mut engine_loop,
            generation,
            Command::ReviewCreate { draft },
        );
        let checked = |id| ProtectedInput::EditCheck {
            id,
            result: EditResult::Accepted,
        };
        let created = |id| ProtectedInput::Write {
            id,
            result: EditResult::Accepted,
        };
        // The answer of the first object comes while the plugin runs; the second one leaves
        // once connected.
        let mut both = |engine_loop: &mut EngineLoop, answer: &dyn Fn(u64) -> ProtectedInput| {
            let first = creations(&mut io);
            assert_eq!(first.len(), 1);
            engine_loop.apply_input(connection(renewing()), now);
            engine_loop.apply_input(EngineInput::Protected(answer(first[0])), now);
            let mut events = events_of(engine_loop, now);
            assert!(creations(&mut io).is_empty());
            engine_loop.apply_input(connection(ConnectionState::Connected), now);
            events.extend(events_of(engine_loop, now));
            let second = creations(&mut io);
            assert_eq!(second.len(), 1, "{events:?}");
            engine_loop.apply_input(EngineInput::Protected(answer(second[0])), now);
            events_of(engine_loop, now)
        };

        let request = both(&mut engine_loop, &checked)
            .into_iter()
            .find_map(|event| match event {
                Event::CreateConfirmationRequired { confirmation } => Some(confirmation.request),
                _ => None,
            })
            .expect("a popup");
        ui(
            &mut engine_loop,
            generation,
            Command::ConfirmCreate { request },
        );
        let report = both(&mut engine_loop, &created)
            .into_iter()
            .find_map(|event| match event {
                Event::CreateFinished { report } => Some(report),
                _ => None,
            })
            .expect("a report");
        assert!(report.is_complete(), "{report:?}");
        assert_eq!(report.created.len(), 2);
    }

    /// What was read stays while the credentials are renewed, and what is asked meanwhile
    /// waits for them. It goes when they cannot be renewed.
    #[test]
    fn renewing_the_credentials_hides_no_value_and_refuses_no_read() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        let generation = engine_loop.engine.generation();
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "api-token");
        for command in [
            Command::OpenDetail {
                key: secret.clone(),
            },
            Command::ShowSecretValues {
                secret: secret.clone(),
            },
        ] {
            ui(&mut engine_loop, generation, command);
        }
        let mut read = None;
        while let Ok(command) = io.try_recv() {
            if let IoCommand::SecretValues(SecretValuesTask::Read { id, .. }) = command {
                read = Some(id);
            }
        }
        let result = SecretValuesResult::Read {
            resource_version: Some("7".to_string()),
            values: Vec::new(),
        };
        let id = read.expect("a read");
        engine_loop.apply_input(
            EngineInput::SecretValues(SecretValuesInput { id, result }),
            now,
        );
        let hidden = |events: &[Event]| {
            events
                .iter()
                .any(|event| matches!(event, Event::SecretValuesHidden { .. }))
        };
        assert!(
            events_of(&mut engine_loop, now)
                .iter()
                .any(|event| matches!(event, Event::SecretValuesShown { .. }))
        );

        engine_loop.apply_input(connection(renewing()), now);
        assert!(!hidden(&events_of(&mut engine_loop, now + 1_000)));
        ui(
            &mut engine_loop,
            generation,
            Command::RequestYaml {
                key: secret.clone(),
            },
        );
        assert!(
            std::iter::from_fn(|| io.try_recv().ok())
                .any(|command| matches!(command, IoCommand::Kinds(KindAction::FetchYaml { .. })))
        );
        engine_loop.apply_input(connection(ConnectionState::Connected), now);
        assert!(!hidden(&events_of(&mut engine_loop, now + 2_000)));

        engine_loop.apply_input(connection(renewing()), now);
        engine_loop.apply_input(connection(failed()), now);
        assert!(hidden(&events_of(&mut engine_loop, now + 3_000)));
    }

    /// Opened over another page, no list says that it changed: its next read does.
    #[test]
    fn the_values_of_a_secret_without_its_list_go_when_it_changes() {
        let (mut engine_loop, mut io) = connected_loop();
        let mut now = system_now();
        let generation = engine_loop.engine.generation();
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "api-token");
        for command in [
            Command::OpenDetail {
                key: secret.clone(),
            },
            Command::ShowSecretValues { secret },
        ] {
            ui(&mut engine_loop, generation, command);
        }
        // The numbers of the reads of its metadata, and of its values.
        let mut asked = || {
            let (mut object, mut values) = (None, None);
            while let Ok(command) = io.try_recv() {
                match command {
                    IoCommand::Kinds(KindAction::FetchDetail { request, .. }) => {
                        object = Some(request);
                    }
                    IoCommand::SecretValues(SecretValuesTask::Read { id, .. }) => values = Some(id),
                    _ => {}
                }
            }
            (object, values)
        };
        let answers = |engine_loop: &mut EngineLoop, request: Option<u64>, version: &str| {
            let object = json!({"apiVersion": "v1", "kind": "Secret", "metadata": {
                "name": "api-token", "namespace": "payments", "uid": "uid-token",
                "resourceVersion": version}});
            let input = crate::kinds::KindInput::Detail {
                request: request.expect("a read of the Secret"),
                outcome: ObjectOutcome::Found(object),
                events: Default::default(),
            };
            engine_loop.apply_input(EngineInput::Kinds(input), system_now());
        };
        let (object, values) = asked();
        answers(&mut engine_loop, object, "7");
        let result = SecretValuesResult::Read {
            resource_version: Some("7".to_string()),
            values: Vec::new(),
        };
        let id = values.expect("a read of its values");
        let read = EngineInput::SecretValues(SecretValuesInput { id, result });
        engine_loop.apply_input(read, now);
        let hidden = |engine_loop: &mut EngineLoop, now: UnixMillis| {
            (events_of(engine_loop, now).iter())
                .any(|event| matches!(event, Event::SecretValuesHidden { .. }))
        };
        for (version, goes) in [("7", false), ("8", true)] {
            now += 10_000;
            assert!(!hidden(&mut engine_loop, now));
            let (object, values) = asked();
            assert_eq!(values, None, "its values are never read again");
            answers(&mut engine_loop, object, version);
            assert_eq!(hidden(&mut engine_loop, now), goes, "{version}");
        }
    }

    /// The kubeconfig could not be read when the host started; "Réessayer" read it.
    #[test]
    fn a_context_read_after_a_retry_lets_the_actions_run() {
        let (mut engine_loop, _io) = loop_of(None);
        let now = system_now();
        engine_loop.apply_input(connection(failed()), now);
        engine_loop.apply_input(
            EngineInput::Connection(ConnectionUpdate::Context {
                name: "dev".to_string(),
                kubeconfig_files: vec![PathBuf::from("/kube/work")],
            }),
            now,
        );
        engine_loop.apply_input(connection(ConnectionState::Connected), now);
        engine_loop.apply_input(signed_in("jane"), now);
        engine_loop.apply_input(
            EngineInput::ExecReady {
                kubectl_found: false,
                path_source: None,
            },
            now,
        );
        hold_pods(&mut engine_loop, 1, now);
        let generation = engine_loop.engine.generation();
        let object = ObjectKey::namespaced(Kind::Pod, "payments", "api-1");
        ui(
            &mut engine_loop,
            generation,
            Command::RequestProtectedAction {
                action: ProtectedAction::Delete { object },
            },
        );
        let events = events_of(&mut engine_loop, now);
        let popup = events.iter().find_map(|event| match event {
            Event::ConfirmationRequired { request } => Some(request),
            _ => None,
        });
        assert_eq!(popup.expect("a popup").context, "dev", "{events:?}");

        // The command to copy names the files it was read from.
        let object = ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "node-1");
        ui(
            &mut engine_loop,
            generation,
            Command::RequestProtectedAction {
                action: ProtectedAction::Drain {
                    object,
                    language: String::new(),
                },
            },
        );
        let events = events_of(&mut engine_loop, now);
        assert!(
            events.iter().any(|event| matches!(
                event,
                Event::ActionUnavailable { code: Code::ExecKubectlNotFound, params, .. }
                    if params.values().any(|value| value.contains("/kube/work"))
            )),
            "{events:?}"
        );
    }

    /// The object of a generic table is not the engine's to look for: the new engine would
    /// say that it does not exist.
    #[test]
    fn a_rebuild_leaves_the_detail_of_a_generic_object_as_it_is() {
        let (mut engine_loop, _io) = connected_loop();
        let now = system_now();
        let generation = engine_loop.engine.generation();
        let deployments = Kind::Resource(ResourceId::of("apps", "deployments"));
        let key = ObjectKey::namespaced(deployments, "payments", "api");
        ui(
            &mut engine_loop,
            generation,
            Command::OpenDetail { key: key.clone() },
        );
        engine_loop.apply_input(EngineInput::Rebuild { store: None }, now);
        let missing: Vec<Event> = events_of(&mut engine_loop, now + 1_000)
            .into_iter()
            .filter(|event| {
                matches!(event, Event::DetailUpdated { detail }
                    if detail.presence == DetailPresence::NotFound)
            })
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(engine_loop.detail.open_key(), Some(&key));
    }

    #[test]
    fn a_new_session_starts_without_the_limits_of_the_last_one() {
        // The last session watched Pods per namespace; the next one (after "Ajouter un
        // dossier…", or another identity) may read them cluster-wide at once, and
        // nothing would withdraw that limit then.
        let (mut engine_loop, _io) = connected_loop();
        let limit = AccessLimit {
            kind: Kind::Pod,
            reason: AccessLimitReason::Rights {
                namespaces: vec!["payments".to_string()],
                code: Code::RbacForbidden,
                params: Params::new(),
                can_i: None,
            },
        };
        let now = system_now();
        let update = EngineInput::Connection;
        engine_loop.apply_input(update(ConnectionUpdate::Limit(limit.clone())), now);
        assert_eq!(engine_loop.connection.limits, std::slice::from_ref(&limit));
        let starting = ConnectionUpdate::State(ConnectionState::Starting);
        engine_loop.apply_input(update(starting), now);
        assert!(engine_loop.connection.limits.is_empty());
        // The new session sends its own.
        engine_loop.apply_input(update(ConnectionUpdate::Limit(limit.clone())), now);
        assert_eq!(engine_loop.connection.limits, [limit]);
    }

    /// The notifications of the new problems (I8) through the loop: a Pod that fails once the
    /// lists are known is announced once; the one that failed already never is.
    #[test]
    fn a_pod_that_starts_to_fail_is_announced_once() {
        use kd_api::issues::Issue;
        use kd_core::model::Delta;

        #[derive(Debug, Default)]
        struct Recorder(Mutex<Vec<String>>);
        impl crate::issue_news::IssueNotifier for Recorder {
            fn listening(&self) -> bool {
                true
            }
            fn notify(&self, issues: Vec<Issue>, _now: UnixMillis) {
                let mut told = self.0.lock().expect("the record");
                told.extend(issues.iter().map(|issue| issue.cause.key.name.to_string()));
            }
        }

        let (mut engine_loop, _io) = connected_loop();
        let recorder = Arc::new(Recorder::default());
        engine_loop.news = super::super::news::NewsTeller::new(Some(recorder.clone()));
        let failing = |name: &str, uid: u8| {
            format!(
                r#"{{"metadata":{{"name":"{name}","namespace":"payments",
                "uid":"00000000-0000-0000-0000-00000000000{uid}"}},
                "spec":{{"containers":[{{"name":"app","image":"app:1"}}]}},
                "status":{{"phase":"Running","containerStatuses":[{{"name":"app","image":"app:1",
                "imageID":"","ready":false,"restartCount":7,
                "state":{{"waiting":{{"reason":"CrashLoopBackOff"}}}}}}]}}}}"#
            )
        };
        let mut now = system_now();
        let mut seq = 0;
        let mut send = |engine_loop: &mut EngineLoop, op: &str, object: &str, now: UnixMillis| {
            seq += 1;
            let delta: Delta = serde_json::from_str(&format!(
                r#"{{"seq":{seq},"at_ms":{now},"kind":"Pod","op":"{op}","object":{object}}}"#
            ))
            .expect("a delta");
            engine_loop.apply_input(EngineInput::Delta(delta), now);
        };
        let run = |engine_loop: &mut EngineLoop, now: &mut UnixMillis, minutes: i64| {
            for _ in 0..minutes * 12 {
                *now += 5_000;
                engine_loop.step(*now);
            }
        };
        send(&mut engine_loop, "init_started", "null", now);
        send(&mut engine_loop, "init_applied", &failing("old-0", 1), now);
        send(&mut engine_loop, "init_done", "null", now);
        run(&mut engine_loop, &mut now, 10);
        assert!(recorder.0.lock().expect("the record").is_empty());

        send(&mut engine_loop, "applied", &failing("api-0", 2), now);
        run(&mut engine_loop, &mut now, 10);
        assert_eq!(*recorder.0.lock().expect("the record"), ["api-0"]);
    }

    #[test]
    fn a_namespace_picked_after_the_clock_was_set_back_is_watched() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        engine_loop.update_interest(now);
        engine_loop.picked_namespaces.insert("shop".to_string());
        engine_loop.update_interest(now - 600_000);
        let mut told = false;
        while let Ok(command) = io.try_recv() {
            told |= matches!(command, IoCommand::Interest(interest) if interest.picked.contains("shop"));
        }
        assert!(told);
    }

    /// What the watch of `kind` in every namespace says, without an object.
    fn watch_says(
        engine_loop: &mut EngineLoop,
        kind: Kind,
        op: DeltaOp,
        error: Option<Code>,
        now: UnixMillis,
    ) {
        let delta = Delta {
            seq: 1,
            at_ms: now,
            kind,
            namespace: None,
            op,
            object: None,
            error,
        };
        engine_loop.apply_input(EngineInput::Delta(delta), now);
    }

    #[test]
    fn the_app_is_offline_once_no_watch_reaches_the_cluster_and_comes_back_by_itself() {
        let (mut engine_loop, _io) = connected_loop();
        let now = system_now();
        engine_loop.apply_input(signed_in("jane"), now);
        for kind in [Kind::Pod, Kind::Event, Kind::ExternalSecret] {
            let scope = Scope {
                kind,
                namespace: None,
            };
            engine_loop.apply_input(EngineInput::Watched(scope), now);
        }
        hold_pods(&mut engine_loop, 1, now);
        let fails = |engine_loop: &mut EngineLoop, kind, code| {
            watch_says(engine_loop, kind, DeltaOp::WatchError, Some(code), now);
        };
        // What an action answers.
        let asks = |engine_loop: &mut EngineLoop| {
            let generation = engine_loop.engine.generation();
            let object = ObjectKey::namespaced(Kind::Pod, "payments", "api-1");
            let action = ProtectedAction::Delete { object };
            ui(
                engine_loop,
                generation,
                Command::RequestProtectedAction { action },
            );
            events_of(engine_loop, now)
                .into_iter()
                .find_map(|event| match event {
                    Event::ConfirmationRequired { .. } => Some(None),
                    Event::ActionUnavailable { code, .. } => Some(Some(code)),
                    _ => None,
                })
        };

        // One lost watch, a refused one, and one that has said nothing yet.
        for _ in 0..3 {
            fails(&mut engine_loop, Kind::Pod, Code::WatchUnreachable);
        }
        fails(&mut engine_loop, Kind::ExternalSecret, Code::RbacForbidden);
        assert!(!engine_loop.connection.unreachable);
        // Once is not enough: the connection they share may just have been closed.
        fails(&mut engine_loop, Kind::Event, Code::WatchError);
        assert!(!engine_loop.connection.unreachable);
        assert_eq!(asks(&mut engine_loop), Some(None));

        fails(&mut engine_loop, Kind::Event, Code::WatchUnreachable);
        assert_eq!(
            *engine_loop.connection.shown_state(),
            ConnectionState::Offline
        );
        assert_eq!(engine_loop.connection.state, ConnectionState::Connected);
        assert!(engine_loop.session_open, "the watches go on");
        assert_eq!(asks(&mut engine_loop), Some(Some(Code::ProtectedOffline)));

        // The watches of a namespace picked start, those of the one left stop: nothing came.
        let picks = |engine_loop: &mut EngineLoop, namespace: &str| {
            let scope = Scope {
                kind: Kind::Secret,
                namespace: Some(namespace.to_string()),
            };
            engine_loop.apply_input(EngineInput::Watched(scope.clone()), now);
            scope
        };
        let left = picks(&mut engine_loop, "payments");
        assert!(engine_loop.connection.unreachable);
        engine_loop.apply_input(
            EngineInput::Unwatched {
                scope: left,
                refused_cluster_wide: false,
            },
            now,
        );
        picks(&mut engine_loop, "shop");
        engine_loop.step(now);
        assert!(engine_loop.connection.unreachable);
        assert_eq!(asks(&mut engine_loop), Some(Some(Code::ProtectedOffline)));

        // An idle watch that is taken up again is enough.
        watch_says(&mut engine_loop, Kind::Event, DeltaOp::Heartbeat, None, now);
        assert!(!engine_loop.connection.unreachable);
        assert_eq!(asks(&mut engine_loop), Some(None));

        // The next session starts without it.
        for _ in 0..2 {
            fails(&mut engine_loop, Kind::Event, Code::WatchUnreachable);
        }
        assert!(engine_loop.connection.unreachable);
        engine_loop.apply_input(connection(failed()), now);
        assert!(!engine_loop.connection.unreachable);
    }

    /// The namespace `payments`: a Service that selects no Pod, an autoscaler and a Pod that is
    /// being deleted.
    fn chains() -> FakeApiServer {
        let server = FakeApiServer::new();
        let pods = json!({"app": "web"});
        let target = json!({"apiVersion": "apps/v1", "kind": "Deployment", "name": "web"});
        let namespaced = "/namespaces/payments";
        for (path, body) in [
            (
                format!("/api/v1{namespaced}/services/web"),
                json!({"kind": "Service", "metadata": {"name": "web"}, "spec": {"selector": pods}}),
            ),
            (
                format!("/apis/autoscaling/v2{namespaced}/horizontalpodautoscalers/web"),
                json!({"kind": "HorizontalPodAutoscaler",
                    "metadata": {"name": "web", "namespace": "payments", "uid": "hpa-1"},
                    "spec": {"scaleTargetRef": target, "maxReplicas": 5}}),
            ),
            (
                format!("/apis/apps/v1{namespaced}/deployments/web"),
                json!({"kind": "Deployment", "metadata": {"name": "web", "uid": "web-1"},
                    "spec": {"replicas": 1}, "status": {"replicas": 1}}),
            ),
            (
                format!("/api/v1{namespaced}/pods/api-1"),
                json!({"kind": "Pod", "metadata": {"name": "api-1", "namespace": "payments",
                    "uid": "00000000-0000-0000-0000-000000000001",
                    "deletionTimestamp": "2026-12-26T10:00:00Z",
                    "finalizers": ["example.com/cleanup"]}}),
            ),
        ] {
            let found = FakeResponse::json(200, &body.to_string());
            server.always(RouteMatch::get(&path), found);
        }
        server
    }

    /// Answers with `server` the reads of the chains that wait in `io`, and gives how many
    /// there were.
    fn answer_chains(
        engine_loop: &mut EngineLoop,
        io: &mut mpsc::UnboundedReceiver<IoCommand>,
        server: &FakeApiServer,
        now: UnixMillis,
    ) -> usize {
        use crate::deletion::{DeletionInput, DeletionTask};
        use crate::reach::{ReachInput, ReachTask};
        use crate::scaling::{ScalingInput, ScalingTask};

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        let mut answered = 0;
        while let Ok(command) = io.try_recv() {
            let input = match command {
                IoCommand::Reach(ReachTask::Read {
                    id,
                    start,
                    versions,
                    refused,
                }) => EngineInput::Reach(ReachInput::Read {
                    id,
                    outcome: runtime
                        .block_on(kd_core::reach::read(server, &start, &versions, &refused)),
                }),
                IoCommand::Reach(ReachTask::Workloads {
                    id,
                    namespaces,
                    refused,
                }) => EngineInput::Reach(ReachInput::Workloads {
                    id,
                    workloads: runtime.block_on(kd_core::reach::read_workloads(
                        server,
                        &namespaces,
                        &refused,
                    )),
                }),
                IoCommand::Scaling(ScalingTask::Read {
                    id,
                    start,
                    kinds,
                    refused,
                }) => EngineInput::Scaling(ScalingInput::Read {
                    id,
                    outcome: runtime
                        .block_on(kd_core::scaling::read(server, &start, &kinds, &refused)),
                }),
                IoCommand::Deletion(DeletionTask::Read {
                    id,
                    object,
                    kind,
                    kinds,
                    refused,
                }) => EngineInput::Deletion(DeletionInput {
                    id,
                    outcome: runtime.block_on(kd_core::deletion::read(
                        server, &object, &kind, &kinds, &refused,
                    )),
                }),
                _ => continue,
            };
            engine_loop.apply_input(input, now);
            answered += 1;
        }
        answered
    }

    /// When each chain that `events` give was read; `None`: it is being read, or it could not
    /// be.
    fn chains_told(events: &[Event]) -> Vec<Option<UnixMillis>> {
        use kd_api::deletion::DeletionState;
        use kd_api::reach::ReachState;
        use kd_api::scaling::ScalingState;

        (events.iter())
            .filter_map(|event| match event {
                Event::ReachUpdated { state, .. } => Some(match state {
                    ReachState::Read { reach } => Some(reach.read_at),
                    _ => None,
                }),
                Event::ScalingUpdated { state, .. } => Some(match state {
                    ScalingState::Read { scaling } => Some(scaling.read_at),
                    _ => None,
                }),
                Event::DeletionUpdated { state, .. } => Some(match state {
                    DeletionState::Read { deletion } => Some(deletion.read_at),
                    _ => None,
                }),
                _ => None,
            })
            .collect()
    }

    /// Something is wrong in each: with a network, it is read again every 30 s.
    #[test]
    fn offline_a_chain_keeps_what_was_read_and_it_is_read_again_with_the_network() {
        const AGAIN_MS: i64 = 30_000;
        for kind in [
            Kind::Resource(kd_api::reach::services()),
            Kind::Resource(kd_api::scaling::autoscalers()),
            Kind::Pod,
        ] {
            let name = if kind == Kind::Pod { "api-1" } else { "web" };
            let (server, cut) = (chains(), FakeApiServer::new());
            for sent in ["services/web", "pods/api-1"] {
                let path = format!("/api/v1/namespaces/payments/{sent}");
                cut.always(RouteMatch::get(&path), no_network());
            }
            let hpa = "/apis/autoscaling/v2/namespaces/payments/horizontalpodautoscalers/web";
            cut.always(RouteMatch::get(hpa), no_network());

            let (mut engine_loop, mut io) = connected_loop();
            let mut now = system_now();
            engine_loop.apply_input(signed_in("jane"), now);
            let everywhere = Scope {
                kind: Kind::Pod,
                namespace: None,
            };
            engine_loop.apply_input(EngineInput::Watched(everywhere), now);
            let deleted: Delta = serde_json::from_str(&format!(
                r#"{{"seq":1,"at_ms":{now},"kind":"Pod","op":"applied","object":
                    {{"metadata":{{"name":"api-1","namespace":"payments",
                    "uid":"00000000-0000-0000-0000-000000000001",
                    "deletionTimestamp":"2026-12-26T10:00:00Z"}},
                    "spec":{{}},"status":{{"phase":"Running"}}}}}}"#
            ))
            .expect("a delta");
            engine_loop.apply_input(EngineInput::Delta(deleted), now);
            watch_says(&mut engine_loop, Kind::Pod, DeltaOp::InitDone, None, now);

            let key = ObjectKey::namespaced(kind, "payments", name);
            let generation = engine_loop.engine.generation();
            ui(&mut engine_loop, generation, Command::OpenDetail { key });
            events_of(&mut engine_loop, now);
            assert!(answer_chains(&mut engine_loop, &mut io, &server, now) > 0);
            let read_at = now;
            let told = chains_told(&events_of(&mut engine_loop, now));
            assert_eq!(told, [Some(read_at)], "{kind:?}");

            // The network goes before the watches tell: this read fails, and says nothing.
            now += AGAIN_MS;
            events_of(&mut engine_loop, now);
            assert_eq!(answer_chains(&mut engine_loop, &mut io, &cut, now), 1);
            let kept = |told: Vec<Option<UnixMillis>>| told.iter().all(|at| *at == Some(read_at));
            let told = chains_told(&events_of(&mut engine_loop, now));
            assert!(kept(told.clone()), "{kind:?}: {told:?}");

            for _ in 0..LOST_AFTER {
                let lost = Some(Code::WatchUnreachable);
                watch_says(&mut engine_loop, Kind::Pod, DeltaOp::WatchError, lost, now);
            }
            for _ in 0..12 {
                now += AGAIN_MS / 3;
                let told = chains_told(&events_of(&mut engine_loop, now));
                assert!(kept(told.clone()), "{kind:?}: {told:?}");
                let asked = answer_chains(&mut engine_loop, &mut io, &cut, now);
                assert_eq!(asked, 0, "{kind:?}: a request without a network");
            }

            watch_says(&mut engine_loop, Kind::Pod, DeltaOp::Heartbeat, None, now);
            events_of(&mut engine_loop, now);
            assert!(answer_chains(&mut engine_loop, &mut io, &server, now) > 0);
            let told = chains_told(&events_of(&mut engine_loop, now));
            assert_eq!(told, [Some(now)], "{kind:?}");
        }
    }

    fn no_network() -> FakeResponse {
        FakeResponse::fail(TransportError::Unreachable {
            server: "https://cluster.test".to_string(),
            reason: "no route".to_string(),
        })
    }

    /// Answers the reads of the pages that wait in `io`; whether there was one.
    fn answer_page(
        engine_loop: &mut EngineLoop,
        io: &mut mpsc::UnboundedReceiver<IoCommand>,
        now: UnixMillis,
    ) -> bool {
        use crate::access::{AccessInput, AccessTask};
        use crate::upgrade::{UpgradeInput, UpgradePart, UpgradeTask};
        use crate::usage_history::{UsageHistoryInput, UsageHistoryTask};

        let mut answered = false;
        while let Ok(command) = io.try_recv() {
            let input = match command {
                IoCommand::Access(AccessTask::Read { id, .. }) => {
                    EngineInput::Access(AccessInput {
                        id,
                        reading: Default::default(),
                    })
                }
                IoCommand::Upgrade(UpgradeTask::Read { id }) => {
                    let cluster = UpgradePart::Cluster(Box::default(), Vec::new());
                    let calls = UpgradePart::Calls(Ok(Default::default()));
                    for part in [cluster, calls] {
                        let input = UpgradeInput { id, part };
                        engine_loop.apply_input(EngineInput::Upgrade(input), now);
                    }
                    answered = true;
                    continue;
                }
                IoCommand::UsageHistory(UsageHistoryTask::Read { id, .. }) => {
                    let result = Ok(Default::default());
                    EngineInput::UsageHistory(UsageHistoryInput::Read { id, result })
                }
                _ => continue,
            };
            engine_loop.apply_input(input, now);
            answered = true;
        }
        answered
    }

    /// When the page that `events` give last was read, and whether it is being read.
    fn page_told(events: &[Event]) -> Option<(Option<UnixMillis>, bool)> {
        use kd_api::usage_history::HistoryState;

        (events.iter().rev()).find_map(|event| match event {
            Event::AccessUpdated { report } => Some((report.read_at, report.reading)),
            Event::UpgradeUpdated { report } => {
                let calls = report
                    .answer
                    .as_ref()
                    .map(|answer| answer.apis.reading_calls);
                Some((report.read_at, report.reading || calls == Some(true)))
            }
            Event::UsageHistoryUpdated { history, .. } => {
                let read = matches!(history, HistoryState::Read { .. });
                Some((read.then_some(0), *history == HistoryState::Reading))
            }
            _ => None,
        })
    }

    #[test]
    fn offline_a_page_keeps_what_was_read_and_it_is_read_again_with_the_network() {
        use kd_api::access::{AccessQuery, Account, AccountKind};
        use kd_api::overview::OverviewRange;
        use kd_api::usage_history::PrometheusTarget;

        let account = Account {
            kind: AccountKind::User,
            namespace: String::new(),
            name: "alice".to_string(),
        };
        let charts = Command::ShowUsageHistory {
            key: ObjectKey::namespaced(Kind::Pod, "payments", "api-1"),
            range: OverviewRange::Hour,
            prometheus: PrometheusTarget::parse("monitoring/prometheus:9090").expect("a Service"),
        };
        for (opens, again) in [
            (
                Command::AskAccess {
                    query: AccessQuery::Account {
                        account,
                        groups: Vec::new(),
                    },
                },
                Some(Command::RefreshAccess),
            ),
            (
                Command::AskUpgrade { target: None },
                Some(Command::RefreshUpgrade),
            ),
            // Read again on its own.
            (charts, None),
        ] {
            let (mut engine_loop, mut io) = connected_loop();
            let mut now = system_now();
            engine_loop.apply_input(signed_in("jane"), now);
            let everywhere = Scope {
                kind: Kind::Pod,
                namespace: None,
            };
            engine_loop.apply_input(EngineInput::Watched(everywhere), now);
            hold_pods(&mut engine_loop, 1, now);
            let generation = engine_loop.engine.generation();
            ui(&mut engine_loop, generation, opens.clone());
            now += 1_000;
            events_of(&mut engine_loop, now);
            assert!(answer_page(&mut engine_loop, &mut io, now), "{opens:?}");
            let read = page_told(&events_of(&mut engine_loop, now));
            let read_at = match read {
                Some((Some(at), false)) => at,
                other => panic!("{opens:?}: {other:?}"),
            };

            for _ in 0..LOST_AFTER {
                let lost = Some(Code::WatchUnreachable);
                watch_says(&mut engine_loop, Kind::Pod, DeltaOp::WatchError, lost, now);
            }
            if let Some(again) = again {
                ui(&mut engine_loop, generation, again);
            }
            for _ in 0..20 {
                now += 60_000;
                let told = page_told(&events_of(&mut engine_loop, now));
                assert!(
                    told.is_none_or(|told| told == (Some(read_at), false)),
                    "{opens:?}: {told:?}"
                );
                assert!(!answer_page(&mut engine_loop, &mut io, now), "{opens:?}");
            }
            watch_says(&mut engine_loop, Kind::Pod, DeltaOp::Heartbeat, None, now);
            events_of(&mut engine_loop, now);
            assert!(answer_page(&mut engine_loop, &mut io, now), "{opens:?}");
        }
    }

    /// Between the loss of the network and the moment the watches tell, a reading fails.
    #[test]
    fn a_page_that_the_network_cuts_keeps_its_answer_and_reads_again() {
        use crate::upgrade::{UpgradeInput, UpgradePart, UpgradeTask};

        let asked = |io: &mut mpsc::UnboundedReceiver<IoCommand>| {
            let mut asked = Vec::new();
            while let Ok(command) = io.try_recv() {
                if let IoCommand::Upgrade(UpgradeTask::Read { id }) = command {
                    asked.push(id);
                }
            }
            asked
        };
        let cut = |engine_loop: &mut EngineLoop, id: u64, now: UnixMillis| {
            let part = UpgradePart::Cluster(Box::default(), Vec::new());
            let input = EngineInput::Upgrade(UpgradeInput { id, part });
            engine_loop.apply_input(EngineInput::Cut(Box::new(input)), now);
        };
        for was_read in [true, false] {
            let (mut engine_loop, mut io) = connected_loop();
            let mut now = system_now();
            engine_loop.apply_input(signed_in("jane"), now);
            let everywhere = Scope {
                kind: Kind::Pod,
                namespace: None,
            };
            engine_loop.apply_input(EngineInput::Watched(everywhere), now);
            hold_pods(&mut engine_loop, 1, now);
            let generation = engine_loop.engine.generation();
            let opens = Command::AskUpgrade { target: None };
            ui(&mut engine_loop, generation, opens);
            events_of(&mut engine_loop, now);
            let mut read_at = was_read.then_some(now);
            if was_read {
                assert!(answer_page(&mut engine_loop, &mut io, now));
                ui(&mut engine_loop, generation, Command::RefreshUpgrade);
                events_of(&mut engine_loop, now);
            }
            let mut ids = asked(&mut io);
            // It tries a few times, then says what misses and leaves the cluster alone.
            for tries_left in (0..4).rev() {
                let [id] = ids.as_slice() else {
                    panic!("{was_read}: {ids:?}");
                };
                now += 1_000;
                cut(&mut engine_loop, *id, now);
                let told = page_told(&events_of(&mut engine_loop, now));
                // What a first reading could not say is on the page; it stays too.
                let kept = *read_at.get_or_insert(now);
                let shown = if tries_left == 0 { now } else { kept };
                assert_eq!(told, Some((Some(shown), false)), "{was_read}: {tries_left}");
                now += 20_000;
                events_of(&mut engine_loop, now);
                assert!(asked(&mut io).is_empty(), "{was_read}: too soon");
                now += 10_000;
                events_of(&mut engine_loop, now);
                ids = asked(&mut io);
            }
            assert!(ids.is_empty(), "{was_read}: {ids:?}");
            now += 3_600_000;
            events_of(&mut engine_loop, now);
            assert!(asked(&mut io).is_empty(), "{was_read}");
            // The user asks: at once.
            ui(&mut engine_loop, generation, Command::RefreshUpgrade);
            events_of(&mut engine_loop, now);
            let ids = asked(&mut io);
            assert_eq!(ids.len(), 1, "{was_read}");
            cut(&mut engine_loop, ids[0], now);
            // The watches tell, then the network is back: at once too, and once.
            for _ in 0..LOST_AFTER {
                let lost = Some(Code::WatchUnreachable);
                watch_says(&mut engine_loop, Kind::Pod, DeltaOp::WatchError, lost, now);
            }
            events_of(&mut engine_loop, now + 60_000);
            assert!(asked(&mut io).is_empty(), "{was_read}: offline");
            watch_says(&mut engine_loop, Kind::Pod, DeltaOp::Heartbeat, None, now);
            events_of(&mut engine_loop, now);
            assert_eq!(asked(&mut io).len(), 1, "{was_read}");
            events_of(&mut engine_loop, now);
            assert!(asked(&mut io).is_empty(), "{was_read}");
        }
    }

    /// Nothing is lost by asking: the page says why it is empty rather than that it is loading.
    #[test]
    fn offline_a_page_that_nobody_read_is_asked_for() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        engine_loop.apply_input(signed_in("jane"), now);
        let everywhere = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        engine_loop.apply_input(EngineInput::Watched(everywhere), now);
        for _ in 0..LOST_AFTER {
            let lost = Some(Code::WatchUnreachable);
            watch_says(&mut engine_loop, Kind::Pod, DeltaOp::WatchError, lost, now);
        }
        assert!(engine_loop.connection.unreachable);
        let generation = engine_loop.engine.generation();
        let opens = Command::AskUpgrade { target: None };
        ui(&mut engine_loop, generation, opens);
        events_of(&mut engine_loop, now);
        assert!(answer_page(&mut engine_loop, &mut io, now));
    }

    /// What `io` was asked for the page "Compare": the numbers of the look-ups, and whether the
    /// other cluster was to be read.
    fn compare_asked(io: &mut mpsc::UnboundedReceiver<IoCommand>) -> (Vec<u64>, bool) {
        let (mut look_ups, mut reads) = (Vec::new(), false);
        while let Ok(command) = io.try_recv() {
            match command {
                IoCommand::Compare(CompareTask::LookUp { id, .. }) => look_ups.push(id),
                IoCommand::Compare(CompareTask::Read { .. }) => reads = true,
                _ => {}
            }
        }
        (look_ups, reads)
    }

    /// Rule S7: a click is for now, and the page says why nothing is read until the network is
    /// back.
    #[test]
    fn offline_the_page_compare_goes_on_saying_that_the_open_cluster_is_away() {
        use crate::compare::{CompareInput, ComparePart};
        use kd_api::compare::{ComparedPlace, OtherAccess};

        let other = ComparedPlace {
            context: Some("eks-francfort".to_string()),
            namespace: "shop".to_string(),
        };
        // The click comes before the network goes, or after.
        for clicks_first in [true, false] {
            let (mut engine_loop, mut io) = connected_loop();
            let mut now = system_now();
            engine_loop.apply_input(signed_in("jane"), now);
            let everywhere = Scope {
                kind: Kind::Pod,
                namespace: None,
            };
            engine_loop.apply_input(EngineInput::Watched(everywhere), now);
            hold_pods(&mut engine_loop, 1, now);
            let generation = engine_loop.engine.generation();
            let asks = |engine_loop: &mut EngineLoop, request: CompareRequest| {
                ui(engine_loop, generation, Command::Compare { request });
            };
            let ask = CompareRequest::Ask {
                left: "shop".to_string(),
                right: other.clone(),
            };
            asks(&mut engine_loop, ask);
            events_of(&mut engine_loop, now);
            let (look_ups, _) = compare_asked(&mut io);
            let access = OtherAccess {
                server: "https://francfort.test".to_string(),
                plugin: None,
                approved: true,
            };
            for id in look_ups {
                let part = ComparePart::Access(access.clone());
                engine_loop.apply_input(EngineInput::Compare(CompareInput { id, part }), now);
            }
            let click = CompareRequest::Read {
                namespace: "shop".to_string(),
            };
            if clicks_first {
                asks(&mut engine_loop, click.clone());
                events_of(&mut engine_loop, now);
                assert!(compare_asked(&mut io).1);
            }
            for _ in 0..LOST_AFTER {
                let lost = Some(Code::WatchUnreachable);
                watch_says(&mut engine_loop, Kind::Pod, DeltaOp::WatchError, lost, now);
            }
            if !clicks_first {
                asks(&mut engine_loop, click);
            }

            let mut says_why = false;
            let mut follow = |engine_loop: &mut EngineLoop, now: UnixMillis| {
                for event in events_of(engine_loop, now) {
                    if let Event::CompareUpdated { report } = event {
                        assert!(!report.reading);
                        says_why = report.not_connected;
                    }
                }
                says_why
            };
            for _ in 0..3 {
                now += 1_000;
                assert!(follow(&mut engine_loop, now), "first: {clicks_first}");
            }
            assert!(!compare_asked(&mut io).1);

            watch_says(&mut engine_loop, Kind::Pod, DeltaOp::Heartbeat, None, now);
            assert!(!follow(&mut engine_loop, now), "first: {clicks_first}");
            let (look_ups, reads) = compare_asked(&mut io);
            assert_eq!((look_ups.len(), reads), (1, false), "only a click reads it");
        }
    }

    /// What the assistant tells the model of the connection is what the window says.
    #[test]
    fn a_question_asked_while_no_watch_reaches_the_cluster_says_offline() {
        use crate::assistant::{ApiKey, AssistantPrefs, MemoryKeyStore};
        use crate::assistant_host::AssistantInput;
        use crate::settings::PreferencesWriter;
        use kd_api::assistant::{AssistantTurn, TurnEnd};

        let (mut engine_loop, _io) = connected_loop();
        let folder = tempfile::tempdir().expect("temp folder");
        let preferences = PreferencesWriter::new(folder.path().join("preferences.toml"));
        let written = preferences.set_assistant(AssistantPrefs {
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            model: Some("fake-model".to_string()),
            key_saved: true,
        });
        if let Some(thread) = written {
            thread.join().expect("preferences written");
        }
        let key = ApiKey::new("kd-witness-llm-key").expect("a valid key");
        let (jobs, mut asked) = mpsc::unbounded_channel();
        engine_loop.assistant = AssistantHost::new(
            jobs,
            Some(preferences),
            Arc::new(MemoryKeyStore::holding(key)),
        );
        let now = system_now();
        let mut connected = |engine_loop: &mut EngineLoop, turn: u32| {
            let generation = engine_loop.engine.generation();
            let question = Command::AssistantAsk {
                turn: AssistantTurn(turn),
                text: "Why?".to_string(),
                focus: None,
                language: "en".to_string(),
            };
            ui(engine_loop, generation, question);
            let ended = AssistantInput::Ended {
                turn: AssistantTurn(turn),
                end: TurnEnd::Stopped,
            };
            engine_loop.apply_input(EngineInput::Assistant(ended), now);
            match asked.try_recv() {
                Ok(AssistantJob::Ask { facts, .. }) => facts.connected,
                _ => panic!("a question"),
            }
        };
        let scope = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        engine_loop.apply_input(EngineInput::Watched(scope), now);
        assert!(connected(&mut engine_loop, 1));
        for _ in 0..2 {
            let lost = Some(Code::WatchUnreachable);
            watch_says(&mut engine_loop, Kind::Pod, DeltaOp::WatchError, lost, now);
        }
        assert!(engine_loop.connection.unreachable);
        assert!(!connected(&mut engine_loop, 2));
        watch_says(&mut engine_loop, Kind::Pod, DeltaOp::Heartbeat, None, now);
        assert!(connected(&mut engine_loop, 3));
    }

    /// An account that may watch one namespace only: its watches all go when it picks another.
    #[test]
    fn another_namespace_picked_offline_does_not_bring_the_connection_back() {
        let (mut engine_loop, _io) = connected_loop();
        let now = system_now();
        let pods_of = |namespace: &str| Scope {
            kind: Kind::Pod,
            namespace: Some(namespace.to_string()),
        };
        let says = |engine_loop: &mut EngineLoop, op, error| {
            let delta = Delta {
                seq: 1,
                at_ms: now,
                kind: Kind::Pod,
                namespace: Some("shop".to_string()),
                op,
                object: None,
                error,
            };
            engine_loop.apply_input(EngineInput::Delta(delta), now);
        };
        engine_loop.apply_input(EngineInput::Watched(pods_of("payments")), now);
        engine_loop.apply_input(EngineInput::Watched(pods_of("shop")), now);
        engine_loop.apply_input(
            EngineInput::Unwatched {
                scope: pods_of("payments"),
                refused_cluster_wide: false,
            },
            now,
        );
        for _ in 0..2 {
            assert!(!engine_loop.connection.unreachable);
            let lost = Some(Code::WatchUnreachable);
            says(&mut engine_loop, DeltaOp::WatchError, lost);
        }
        assert!(engine_loop.connection.unreachable);

        engine_loop.apply_input(
            EngineInput::Unwatched {
                scope: pods_of("shop"),
                refused_cluster_wide: false,
            },
            now,
        );
        engine_loop.apply_input(EngineInput::Watched(pods_of("shop")), now);
        engine_loop.step(now);
        assert!(engine_loop.connection.unreachable);
        says(&mut engine_loop, DeltaOp::Heartbeat, None);
        assert!(!engine_loop.connection.unreachable);
    }

    /// Why the kinds of the cluster are asked for again since the last call.
    fn reads_of_kinds(io: &mut mpsc::UnboundedReceiver<IoCommand>) -> Vec<WhyRead> {
        let mut asked = Vec::new();
        while let Ok(command) = io.try_recv() {
            if let IoCommand::Kinds(KindAction::ReadKinds(why)) = command {
                asked.push(why);
            }
        }
        asked
    }

    #[test]
    fn what_defines_kinds_reads_them_again_once_the_cluster_took_it() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        let deletes = |id, group: &str, plural: &str| ProtectedTask::Delete {
            id,
            target: crate::live_runtime::delete_target::DeleteTarget {
                group: group.to_string(),
                version: "v1".to_string(),
                plural: plural.to_string(),
                namespaced: false,
                namespace: None,
                name: "x".to_string(),
                uid: "u".to_string(),
                kind_name: String::new(),
                consequences: Vec::new(),
                force: false,
            },
        };
        let answer = |engine_loop: &mut EngineLoop, id, result| {
            let input = ProtectedInput::Delete { id, result };
            engine_loop.apply_input(EngineInput::Protected(input), now);
        };
        let refused = || DeleteResult::Failed {
            code: Code::RbacForbidden,
            params: Params::new(),
        };
        let definitions = ("apiextensions.k8s.io", "customresourcedefinitions");
        let tasks = vec![
            deletes(1, definitions.0, definitions.1),
            deletes(2, definitions.0, definitions.1),
            deletes(3, "", "nodes"),
            deletes(4, "apiregistration.k8s.io", "apiservices"),
        ];
        engine_loop.dispatch_protected(tasks);
        assert!(reads_of_kinds(&mut io).is_empty(), "nothing changed yet");
        answer(&mut engine_loop, 1, refused());
        answer(&mut engine_loop, 3, DeleteResult::Requested);
        assert!(reads_of_kinds(&mut io).is_empty());
        for id in [2, 4] {
            answer(&mut engine_loop, id, DeleteResult::Requested);
            assert_eq!(reads_of_kinds(&mut io), [WhyRead::Changed], "{id}");
        }

        // A creation counts, its dry run does not.
        let created = |id, dry_run| ProtectedTask::Create {
            id,
            target: Arc::new(crate::live_runtime::create_target::CreateTarget {
                shown: kd_api::create::CreateObject {
                    kind_name: "ConstraintTemplate".to_string(),
                    api_version: "templates.gatekeeper.sh/v1".to_string(),
                    namespace: None,
                    name: "x".to_string(),
                    generated: false,
                    line: 1,
                    unchecked: false,
                },
                group: "templates.gatekeeper.sh".to_string(),
                version: "v1".to_string(),
                plural: "constrainttemplates".to_string(),
                secret: false,
                object: serde_json::Value::Null,
            }),
            dry_run,
        };
        engine_loop.dispatch_protected(vec![created(5, true), created(6, false)]);
        for (id, read) in [(5, false), (6, true)] {
            let result = EditResult::Accepted;
            let input = ProtectedInput::Write { id, result };
            engine_loop.apply_input(EngineInput::Protected(input), now);
            assert_eq!(!reads_of_kinds(&mut io).is_empty(), read, "{id}");
        }
    }

    #[test]
    fn a_page_or_a_list_that_is_refreshed_reads_the_kinds_again() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = engine_loop.engine.generation();
        for command in [
            Command::Refresh,
            Command::RefreshCompliance,
            Command::RefreshScans,
        ] {
            ui(&mut engine_loop, now, command);
            assert_eq!(reads_of_kinds(&mut io), [WhyRead::Refreshed]);
        }
        let before = Generation {
            context_gen: now.context_gen + 1,
            ..now
        };
        ui(&mut engine_loop, before, Command::RefreshCompliance);
        ui(&mut engine_loop, now, Command::LeaveCompliance);
        assert!(reads_of_kinds(&mut io).is_empty());
    }

    /// What alice read is not told to bob, who signs in after her: the page asks and it is read
    /// again. The YAML asked for before the session is there waits for it.
    #[test]
    fn another_user_is_told_nothing_that_the_first_one_read() {
        let (mut engine_loop, mut io) = connected_loop();
        let now = system_now();
        engine_loop.apply_input(signed_in("alice"), now);
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let asks = |engine_loop: &mut EngineLoop| {
            let generation = engine_loop.engine.generation();
            for command in [
                Command::OpenDetail { key: pod.clone() },
                Command::RequestYaml { key: pod.clone() },
                Command::AskAccess {
                    query: kd_api::access::AccessQuery::Who {
                        question: kd_api::access::AccessQuestion::ReadSecrets,
                        namespaces: Vec::new(),
                    },
                },
            ] {
                ui(engine_loop, generation, command);
            }
        };
        let report = |events: &[Event]| {
            events.iter().find_map(|event| match event {
                Event::AccessUpdated { report } => Some((report.reading, report.answer.is_some())),
                _ => None,
            })
        };
        asks(&mut engine_loop);
        assert_eq!(
            report(&events_of(&mut engine_loop, now)),
            Some((true, false))
        );
        let mut yaml = None;
        while let Ok(command) = io.try_recv() {
            match command {
                IoCommand::Detail(DetailAction::FetchYaml { request, .. }) => yaml = Some(request),
                IoCommand::Access(crate::access::AccessTask::Read { id, .. }) => {
                    let reading = kd_core::access_rights::Reading::default();
                    let input = crate::access::AccessInput { id, reading };
                    engine_loop.apply_input(EngineInput::Access(input), now);
                }
                _ => {}
            }
        }
        let yaml = yaml.expect("a read");
        let read = |engine_loop: &mut EngineLoop| {
            engine_loop.apply_input(
                EngineInput::Detail(DetailInput::Yaml {
                    request: yaml,
                    key: pod.clone(),
                    outcome: crate::detail::YamlOutcome::Ready {
                        text: kd_api::detail::YamlText::new("kind: Pod\n".to_string()),
                        metadata_only: false,
                        base: None,
                    },
                }),
                now,
            );
        };
        let events = events_of(&mut engine_loop, now);
        assert_eq!(report(&events), Some((false, true)));

        // bob signs in, while the YAML of alice is on its way.
        let signs_in = |engine_loop: &mut EngineLoop, user: &str| {
            engine_loop.apply_input(connection(ConnectionState::Starting), now);
            engine_loop.apply_input(EngineInput::Rebuild { store: None }, now);
            engine_loop.apply_input(signed_in(user), now);
        };
        signs_in(&mut engine_loop, "bob");
        read(&mut engine_loop);
        asks(&mut engine_loop);
        let events = events_of(&mut engine_loop, now);
        assert_eq!(report(&events), Some((true, false)));
        let answered = |events: &[Event]| {
            events
                .iter()
                .any(|event| matches!(event, Event::YamlReady { .. } | Event::YamlFailed { .. }))
        };
        assert!(!answered(&events), "{events:?}");
        let fetched = |io: &mut mpsc::UnboundedReceiver<IoCommand>| {
            detail_actions(io)
                .iter()
                .filter(|action| matches!(action, DetailAction::FetchYaml { .. }))
                .count()
        };
        assert_eq!(fetched(&mut io), 0);
        engine_loop.apply_input(connection(ConnectionState::Connected), now);
        assert_eq!(fetched(&mut io), 1);

        // The session of carol cannot be made: what waits is answered.
        signs_in(&mut engine_loop, "carol");
        asks(&mut engine_loop);
        assert!(!answered(&events_of(&mut engine_loop, now)));
        engine_loop.apply_input(connection(failed()), now);
        assert!(answered(&events_of(&mut engine_loop, now)));
        assert_eq!(fetched(&mut io), 0);
    }

    /// A Secret that is missing where nothing can write it is the cause for sure (R9): only a
    /// cluster that said it has no External Secrets is one.
    #[test]
    fn the_engine_knows_that_the_cluster_has_no_external_secrets() {
        let (mut engine_loop, _io) = loop_of(Some("lab"));
        let now = system_now();
        let none = |engine_loop: &EngineLoop| {
            engine_loop
                .engine
                .state()
                .unserved
                .contains(&Kind::ExternalSecret)
        };
        let say = |engine_loop: &mut EngineLoop, input: EngineInput| {
            engine_loop.apply_input(input, now);
            none(engine_loop)
        };
        let api = |state| EngineInput::Connection(ConnectionUpdate::EsoApi(state));
        assert!(!none(&engine_loop), "nobody asked yet");
        assert!(!say(&mut engine_loop, api(EsoApiState::Unknown)));
        assert!(say(&mut engine_loop, api(EsoApiState::Absent)));
        // Another partition for the same cluster.
        assert!(say(&mut engine_loop, EngineInput::Rebuild { store: None }));
        // Installed since the connection.
        let kinds = |plurals: &[(&str, &str, Kind)]| {
            let mut list = KindList {
                kinds: kd_core::kinds::builtin_kinds(),
                ..KindList::default()
            };
            let pod = list.by_kind(Kind::Pod).expect("the Pods").clone();
            for (group, plural, kind) in plurals {
                list.kinds.push(ResourceKind {
                    group: group.to_string(),
                    plural: plural.to_string(),
                    kind: *kind,
                    ..pod.clone()
                });
            }
            EngineInput::Kinds(crate::kinds::KindInput::Kinds(list))
        };
        let installed = [(
            "external-secrets.io",
            "externalsecrets",
            Kind::ExternalSecret,
        )];
        assert!(!say(&mut engine_loop, kinds(&installed)));
        assert!(say(&mut engine_loop, kinds(&[])));
        let served = EsoApiState::Served {
            version: "v1".to_string(),
        };
        assert!(!say(&mut engine_loop, api(served)));

        // Installed without the ClusterSecretStores.
        let stores = |engine_loop: &EngineLoop| {
            let unserved = &engine_loop.engine.state().unserved;
            [Kind::SecretStore, Kind::ClusterSecretStore].map(|kind| unserved.contains(&kind))
        };
        assert_eq!(stores(&engine_loop), [false; 2], "nobody read its kinds");
        let store = ("external-secrets.io", "secretstores", Kind::SecretStore);
        engine_loop.apply_input(kinds(&[installed[0], store]), now);
        assert_eq!(stores(&engine_loop), [false, true]);
    }

    #[test]
    fn a_wall_clock_jump_is_a_wake_up() {
        let start = Instant::now();
        let mut detector = WakeDetector::new(1_000_000, start);
        // Too early to check.
        assert!(!detector.check(1_000_000 + 60_000, start + Duration::from_secs(1)));
        // Both clocks moved 5 s: nothing.
        assert!(!detector.check(1_005_000, start + Duration::from_secs(5)));
        // 5 s of monotonic time, 8 h of wall time: the machine slept.
        assert!(detector.check(1_005_000 + 8 * 3_600_000, start + Duration::from_secs(10)));
        // The clock was set back.
        assert!(detector.check(1_000_000, start + Duration::from_secs(15)));
    }
}
