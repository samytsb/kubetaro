//! Where the data of a render comes from.
//!
//! The UI reads its data through a [`Source`]: either a running kd-shell host
//! ([`RunningHost`]: the live host, or the no-context start before a pick), or a fixed
//! [`Fixture`] for tests and headless renders. Each render takes one [`Frame`] from it:
//! the published views (an `Arc` each, kept for the frame), a copy of the host status
//! (with the live connection) and the host clock.
//!
//! Events from the engine are drained on the UI thread, after the waker said there is
//! news, and folded into [`HostData`] by [`HostData::apply`], which drops stale messages
//! as the kd-api rule says: a message of another context, or a view notification older
//! than the last one applied, is ignored.
//!
//! # Live mode
//!
//! The host is a [`kd_shell::LiveHost`] behind [`kd_shell::Host`]: the
//! same views, events and status, plus [`HostStatus::connection`]. The UI answers the
//! connection with [`Source::answer`] (approve or reject an exec plugin, cancel, retry)
//! and opens another context with [`Source::switch_context`], which starts a new live
//! host on that context and stops the old one (its plugin is killed). Nothing here runs
//! a command, reads a Secret or writes to the cluster (rule L8).
//!
//! When the launch rule gives no context ([`kd_shell::launch`]), the host is a
//! [`kd_shell::NoContextHost`]: the context list and nothing else (no thread, no
//! plugin, no request). The first pick goes through [`Source::switch_context`] too and
//! starts exactly the host of a launch with `--context NAME`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::Duration;

use kd_api::chain::ChainDocument;
use kd_api::charts::{EsoKpis, EsoSegments};
use kd_api::connection::{ConnectionEvent, ConnectionState, LoginTerminalOutcome};
use kd_api::detail::{DetailView, YamlText};
use kd_api::fleet::{FleetCell, FleetSnapshot};
use kd_api::helm_change::HelmProgram;
use kd_api::resources::{KindList, KindView};
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::usage::UsageSnapshot;
use kd_api::view::{TableId, TableSnapshot};
use kd_api::{
    Code, Command, ConnectionCommand, Event, EventMessage, Generation, ObjectKey, Params,
    UnixMillis,
};
use kd_shell::pod_files::PodFiles;
use kd_shell::pod_shell::PodShells;
use kd_shell::release_changes::ReleaseChanges;
use kd_shell::{ContextEntry, Host, HostChoice, HostError, HostStatus, LiveConfig};
use tokio::sync::Notify;

use crate::logs::SharedLogs;
use crate::state::UiState;

/// How often the UI is woken up even without news from the engine, so that ages and
/// times move on.
pub const CLOCK_WAKE_INTERVAL: Duration = Duration::from_secs(1);

/// The number of notices kept for the sidebar foot.
pub const MAX_NOTICES: usize = 8;

/// Where the contexts of the picker come from: the kubeconfig files read, in merge
/// order, why the list is empty or incomplete, and the files opened in the app with what
/// became of each (local files only).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KubeconfigSource {
    /// The files read, in merge order, each once (the launch sources, then the files
    /// opened in the app that read).
    pub files: Vec<PathBuf>,
    /// Why the list is empty or incomplete (`auth.kubeconfig_not_found`,
    /// `auth.kubeconfig_invalid`): its code and parameters (a path, never the text).
    pub error: Option<(Code, Params)>,
    /// The home folder, shown as `~` at the start of a path.
    pub home: Option<PathBuf>,
    /// The kubeconfig files opened in the app ("Open a kubeconfig file…", remembered
    /// from one launch to the next), in their order, each with its state: the files box
    /// of the picker ([`crate::ui::picker`]). Empty: the picker is frame A7 without its
    /// environment labels.
    pub added: Vec<kd_shell::AddedKubeconfig>,
}

impl KubeconfigSource {
    /// Where the contexts of `list` come from, for a configuration of home `home`.
    pub fn of(list: &kd_shell::ContextList, home: Option<&Path>) -> KubeconfigSource {
        KubeconfigSource {
            files: list.files.clone(),
            error: list.error.clone(),
            home: home.map(Path::to_path_buf),
            added: list.added.clone(),
        }
    }

    /// `path` as the picker shows it: the home folder as `~`.
    pub fn shown(&self, path: &Path) -> String {
        if let Some(home) = &self.home
            && let Ok(rest) = path.strip_prefix(home)
        {
            if rest.as_os_str().is_empty() {
                return "~".to_string();
            }
            return format!("~/{}", rest.display());
        }
        path.display().to_string()
    }

    /// The parameters of a code as the picker shows them: the `path` as
    /// [`KubeconfigSource::shown`], and every value without its bidi and control
    /// characters ([`crate::text::display_safe`]): a file name may hold them.
    pub fn shown_params(&self, params: &Params) -> Params {
        let mut params = params.clone();
        if let Some(path) = params.get_mut(kd_api::codes::param::PATH) {
            *path = self.shown(Path::new(path.as_str()));
        }
        for value in params.values_mut() {
            let clean = crate::text::display_safe(value).into_owned();
            *value = clean;
        }
        params
    }
}

/// The host that runs now and what the UI needs around it. Replaced as a whole on a
/// context switch.
struct HostSlot {
    host: Host,
    contexts: Arc<[ContextEntry]>,
    /// Where the contexts come from (the sub-line and the empty states of the picker).
    kubeconfig: Arc<KubeconfigSource>,
    /// The configuration of the live host (or of the no-context start), to start it
    /// again on another context. It also holds the kubeconfig files opened in the app
    /// (through its preferences writer, and for this run only).
    live: LiveConfig,
}

impl HostSlot {
    /// Starts `choice`; the waker only signals `notify` (kd-shell rule: never the host).
    fn start(choice: HostChoice, notify: &Arc<Notify>) -> Result<HostSlot, HostError> {
        let (live, mut kubeconfig) = match &choice {
            // The kubeconfig is read without any network access.
            HostChoice::Live(config) => {
                let list = kd_shell::read_contexts(config);
                let source = KubeconfigSource::of(&list, config.home.as_deref());
                ((**config).clone(), source)
            }
            // The no-context start reads it itself (below).
            HostChoice::NoContext(config) => ((**config).clone(), KubeconfigSource::default()),
        };
        let waker_notify = Arc::clone(notify);
        let host = Host::start_with_waker(choice, move || waker_notify.notify_one())?;
        if let Host::NoContext(idle) = &host {
            kubeconfig = KubeconfigSource::of(idle.context_list(), idle.config().home.as_deref());
        }
        let contexts: Arc<[ContextEntry]> = host.contexts().to_vec().into();
        Ok(HostSlot {
            host,
            contexts,
            kubeconfig: Arc::new(kubeconfig),
            live,
        })
    }
}

/// A running kd-shell host (live, or the no-context start) and what the UI needs
/// around it.
pub struct RunningHost {
    slot: RwLock<HostSlot>,
    notify: Arc<Notify>,
    /// Notices known before the first event (the restart after a core panic).
    startup: Vec<(Code, Params)>,
}

impl std::fmt::Debug for RunningHost {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RunningHost")
            .field("host", &self.read().host)
            .finish()
    }
}

impl RunningHost {
    /// The slot, for reading (a poisoned lock still holds a usable host).
    fn read(&self) -> RwLockReadGuard<'_, HostSlot> {
        self.slot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The slot, for replacing the host.
    fn write(&self) -> RwLockWriteGuard<'_, HostSlot> {
        self.slot
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A fixed set of data, for tests and headless renders. It renders as the live host does
/// (connection, banner, dialogs), from its status and data. Whatever the UI does on it
/// starts nothing: commands, connection answers and context switches are recorded
/// ([`Fixture::sent`], [`Fixture::switched`]), and opening or forgetting a kubeconfig
/// file does nothing. It holds no configuration a
/// host could start from: `offline` only feeds the diagnostic report, which never writes.
#[derive(Debug)]
pub struct Fixture {
    /// The Pods view.
    pub pods: Arc<TableSnapshot<PodRow>>,
    /// The ExternalSecrets view.
    pub external_secrets: Arc<TableSnapshot<ExternalSecretRow>>,
    /// The host status.
    pub status: HostStatus,
    /// The host clock.
    pub now: UnixMillis,
    /// The contexts of the picker.
    pub contexts: Vec<ContextEntry>,
    /// Where they come from (the sub-line of the picker).
    pub kubeconfig: KubeconfigSource,
    /// What the events would have said (chain, ESO summary, charts).
    pub data: HostData,
    /// Commands the UI sent, in order (tests read them).
    pub sent: Mutex<Vec<(Generation, Command)>>,
    /// Contexts the UI switched to, in order (tests read them).
    pub switched: Mutex<Vec<String>>,
    /// The kinds of the generic browser (none by default).
    pub kinds: Arc<KindList>,
    /// The generic table.
    pub kind_view: Arc<KindView>,
    /// The configuration of the window a live start opens offline
    /// ([`Source::offline`]): its diagnostic report reads the installation key and the
    /// panic reports of that configuration.
    pub offline: Option<LiveConfig>,
    /// The index of the command palette (empty by default).
    pub palette: kd_shell::palette::PaletteCell,
    /// The Nodes and the Pods of the Overview (nothing to draw by default).
    pub fleet: FleetCell,
    /// The CPU and memory used (nothing read by default).
    pub usage: Arc<UsageSnapshot>,
    /// Where the settings dialog of the assistant saves its key: a key store in memory
    /// (never the Keychain), or the one of the configuration of [`Source::offline`].
    pub key_store: Arc<dyn kd_shell::ApiKeyStore>,
    /// The shells of the panel (none by default; `PodShells::draw` adds some).
    pub shells: PodShells,
    /// The files of the containers (none by default; `PodFiles::draw_folder` and
    /// `PodFiles::draw_copy` show some).
    pub files: PodFiles,
    /// The changes of the releases (none by default; `ReleaseChanges::draw_view` and
    /// `ReleaseChanges::draw_operation` show some).
    pub releases: ReleaseChanges,
}

impl Fixture {
    /// A fixture with these views, status and clock. Its status is used as given. It
    /// lists no context and reads no kubeconfig file ([`KubeconfigSource::default`]):
    /// the fixtures that show the picker set them (`crate::fixture::fixture_contexts`,
    /// feature `fixtures`).
    pub fn new(
        pods: TableSnapshot<PodRow>,
        external_secrets: TableSnapshot<ExternalSecretRow>,
        status: HostStatus,
        now: UnixMillis,
    ) -> Fixture {
        Fixture {
            pods: Arc::new(pods),
            external_secrets: Arc::new(external_secrets),
            status,
            now,
            contexts: Vec::new(),
            kubeconfig: KubeconfigSource::default(),
            data: HostData::default(),
            sent: Mutex::new(Vec::new()),
            switched: Mutex::new(Vec::new()),
            kinds: Arc::new(KindList {
                discovered_at: Some(now),
                ..KindList::default()
            }),
            kind_view: Arc::new(KindView::closed()),
            offline: None,
            palette: kd_shell::palette::PaletteCell::new(),
            fleet: FleetCell::default(),
            usage: Arc::default(),
            key_store: Arc::new(kd_shell::MemoryKeyStore::default()),
            shells: PodShells::default(),
            files: PodFiles::default(),
            releases: ReleaseChanges::default(),
        }
    }

    /// The commands sent so far.
    pub fn sent_commands(&self) -> Vec<(Generation, Command)> {
        match self.sent.lock() {
            Ok(sent) => sent.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// The contexts switched to so far.
    pub fn switched_contexts(&self) -> Vec<String> {
        match self.switched.lock() {
            Ok(switched) => switched.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Records a command.
    fn record(&self, generation: Generation, command: Command) {
        match self.sent.lock() {
            Ok(mut sent) => sent.push((generation, command)),
            Err(poisoned) => poisoned.into_inner().push((generation, command)),
        }
    }
}

/// Where the UI reads its data and sends its commands. Cheap to clone.
#[derive(Debug, Clone)]
pub enum Source {
    /// A running host (live, or the no-context start).
    Host(Arc<RunningHost>),
    /// Fixed data.
    Fixture(Arc<Fixture>),
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Source::Host(a), Source::Host(b)) => Arc::ptr_eq(a, b),
            (Source::Fixture(a), Source::Fixture(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Source {
    /// Starts the host of `choice` (the live host, or the no-context start). The engine
    /// thread wakes the UI through a notifier (cheap, never blocks,
    /// coalesces wake-ups), and a small clock thread wakes it once per
    /// [`CLOCK_WAKE_INTERVAL`] so that ages move on.
    pub fn start(choice: HostChoice) -> Result<Source, HostError> {
        Source::start_with_notice(choice, None)
    }

    /// [`Source::start`], with a notice the UI shows from the first render (the
    /// "Le moteur a redémarré" of a process relaunched after a core panic).
    pub fn start_with_notice(
        choice: HostChoice,
        notice: Option<(Code, Params)>,
    ) -> Result<Source, HostError> {
        let notify = Arc::new(Notify::new());
        let slot = HostSlot::start(choice, &notify)?;
        spawn_clock_thread(Arc::downgrade(&notify));
        Ok(Source::Host(Arc::new(RunningHost {
            slot: RwLock::new(slot),
            notify,
            startup: notice.into_iter().collect(),
        })))
    }

    /// The window of an app that stays offline after too many restarts in 10 minutes
    /// (core panics): no host runs, nothing is read from the cache, the views are
    /// empty, the context switcher names the context of `config`, and `notice`
    /// (`generic.engine_offline`) fills the banner. Reads the kubeconfig without any
    /// network access.
    pub fn offline(config: &LiveConfig, notice: (Code, Params), now: UnixMillis) -> Source {
        let list = kd_shell::read_contexts(config);
        let mut status = HostStatus {
            now,
            phase: kd_shell::HostPhase::Stopped,
            ..HostStatus::default()
        };
        status.connection.state = kd_api::connection::ConnectionState::Offline;
        status.connection.context = list
            .contexts
            .iter()
            .find(|context| context.current)
            .map(|context| context.name.clone());
        let mut fixture = Fixture::new(
            TableSnapshot::empty(TableId::Pods),
            TableSnapshot::empty(TableId::ExternalSecrets),
            status,
            now,
        );
        fixture.kubeconfig = KubeconfigSource::of(&list, config.home.as_deref());
        fixture.contexts = list.contexts;
        fixture.data.notices.push(notice);
        fixture.key_store = Arc::clone(&config.key_store);
        fixture.offline = Some(config.clone());
        Source::fixture(fixture)
    }

    /// Where the API key of the assistant is kept: the key store of the live
    /// configuration (the one the host reads the key from), or the one of fixed data.
    /// Its methods block: call them off the UI thread.
    pub fn key_store(&self) -> Arc<dyn kd_shell::ApiKeyStore> {
        match self {
            Source::Host(running) => Arc::clone(&running.read().live.key_store),
            Source::Fixture(fixture) => Arc::clone(&fixture.key_store),
        }
    }

    /// The diagnostic report of the host shown ([`kd_shell::Host::diagnostic_report`]).
    /// The offline window of a live start reports with its configuration (the
    /// installation key, the panic reports); other fixed data gives the report of its
    /// status, with pseudonyms for this report only.
    pub fn diagnostic_report(&self, env: &kd_shell::ReportEnv) -> String {
        match self {
            Source::Host(running) => running.read().host.diagnostic_report(env),
            Source::Fixture(fixture) => match &fixture.offline {
                Some(config) => kd_shell::diagnostic::offline_report(
                    config,
                    &fixture.status,
                    &fixture.contexts,
                    env,
                ),
                None => kd_shell::diagnostic::standalone_report(
                    &fixture.status,
                    &fixture.contexts,
                    env,
                    fixture.now,
                ),
            },
        }
    }

    /// Stops the host (its threads, and the exec plugin of the live host) without
    /// waiting for the source to be dropped: the relaunch after a core panic ends the
    /// process with `exit`, which runs no destructor. Nothing for fixed data.
    pub fn stop_host(&self) {
        if let Source::Host(running) = self {
            let _ = running.write().host.stop();
        }
    }

    /// Every kubeconfig file opened in the app ("Open a kubeconfig file…", the
    /// remembered ones included: [`LiveConfig::added_kubeconfig_files`]), for the
    /// relaunch after a core panic (`--added-kubeconfig`): a write of the preferences
    /// that failed or was cut by `exit` cannot lose a file the shown context may come
    /// from, and a file forgotten here is not passed on. Empty for fixed data (its core
    /// never stops, so it never relaunches).
    pub fn added_kubeconfigs(&self) -> Vec<PathBuf> {
        match self {
            Source::Host(running) => running.read().live.added_kubeconfig_files(),
            Source::Fixture(_) => Vec::new(),
        }
    }

    /// Whether the core of the live host stopped on its own (a panic): the app then
    /// relaunches itself ([`crate::restart::relaunch_after_core_stop`]). `false` for
    /// the no-context start and for fixed data.
    pub fn core_stopped(&self) -> bool {
        match self {
            Source::Host(running) => running.read().host.core_stopped(),
            Source::Fixture(_) => false,
        }
    }

    /// A source over fixed data.
    pub fn fixture(fixture: Fixture) -> Source {
        Source::Fixture(Arc::new(fixture))
    }

    /// The notifier the engine thread signals, `None` for a fixture.
    pub fn notifier(&self) -> Option<Arc<Notify>> {
        match self {
            Source::Host(running) => Some(Arc::clone(&running.notify)),
            Source::Fixture(_) => None,
        }
    }

    /// The shells open in the panel of the app ([`crate::shell_panel`]).
    pub fn shells(&self) -> PodShells {
        match self {
            Source::Host(running) => running.read().host.shells(),
            Source::Fixture(fixture) => fixture.shells.clone(),
        }
    }

    /// The files of the containers ([`crate::pod_files`]).
    pub fn files(&self) -> PodFiles {
        match self {
            Source::Host(running) => running.read().host.files(),
            Source::Fixture(fixture) => fixture.files.clone(),
        }
    }

    /// The changes of the Helm releases ([`crate::release_changes`]).
    pub fn releases(&self) -> ReleaseChanges {
        match self {
            Source::Host(running) => running.read().host.releases(),
            Source::Fixture(fixture) => fixture.releases.clone(),
        }
    }

    /// The data of one render. Never blocks for long: views are loaded lock-free, the
    /// status is a copy taken under a short lock.
    pub fn frame(&self) -> Frame {
        match self {
            Source::Host(running) => {
                let slot = running.read();
                Frame {
                    pods: slot.host.pods().load(),
                    external_secrets: slot.host.external_secrets().load(),
                    kinds: slot.host.kinds().load(),
                    kind_view: slot.host.kind_view().load(),
                    fleet: slot.host.fleet().load(),
                    usage: slot.host.usage().load(),
                    status: Arc::new(slot.host.status()),
                    now: slot.host.now(),
                    contexts: Arc::clone(&slot.contexts),
                    kubeconfig: Arc::clone(&slot.kubeconfig),
                    helm: slot.host.releases().program(),
                    changing: changing(&slot.host.releases()),
                }
            }
            Source::Fixture(fixture) => Frame {
                pods: Arc::clone(&fixture.pods),
                external_secrets: Arc::clone(&fixture.external_secrets),
                kinds: Arc::clone(&fixture.kinds),
                kind_view: Arc::clone(&fixture.kind_view),
                fleet: fixture.fleet.load(),
                usage: Arc::clone(&fixture.usage),
                status: Arc::new(fixture.status.clone()),
                now: fixture.now,
                contexts: fixture.contexts.clone().into(),
                kubeconfig: Arc::new(fixture.kubeconfig.clone()),
                helm: fixture.releases.program(),
                changing: changing(&fixture.releases),
            },
        }
    }

    /// What the UI knows before the first event: nothing for a host, the fixture's
    /// data otherwise.
    pub fn initial_data(&self) -> HostData {
        match self {
            Source::Host(running) => HostData {
                notices: running.startup.clone(),
                ..HostData::default()
            },
            Source::Fixture(fixture) => fixture.data.clone(),
        }
    }

    /// Every waiting event, oldest first (none for a fixture). Never blocks.
    pub fn drain_events(&self) -> Vec<EventMessage> {
        match self {
            Source::Host(running) => running.read().host.events().drain(),
            Source::Fixture(_) => Vec::new(),
        }
    }

    /// Sends a command tagged with the generation of the view the UI shows.
    pub fn send(&self, generation: Generation, command: Command) -> Result<(), HostError> {
        match self {
            Source::Host(running) => running.read().host.send(generation, command),
            Source::Fixture(fixture) => {
                fixture.record(generation, command);
                Ok(())
            }
        }
    }

    /// Answers the live connection: approve or reject an exec plugin, cancel a running
    /// plugin, retry after a failure. Tagged with the generation of the Pods view, as
    /// [`kd_shell::LiveHost::answer`] does. The no-context start has no connection to
    /// answer: it ignores the command.
    pub fn answer(&self, request: ConnectionCommand) -> Result<(), HostError> {
        match self {
            Source::Host(running) => match &running.read().host {
                Host::Live(host) => host.answer(request),
                Host::NoContext(_) => Ok(()),
            },
            Source::Fixture(fixture) => {
                let generation = kd_shell::generation_of(&fixture.pods);
                fixture.record(generation, Command::Connection { request });
                Ok(())
            }
        }
    }

    /// Opens `context` instead of the context shown (live mode, rule L2), or as the
    /// first pick of the no-context start: starts a new live host on it
    /// ([`kd_shell::launch::pick`]: exactly the host of a launch with `--context`,
    /// which saves it as the last context once its threads run, before its start
    /// returns), then stops the old one, which kills its running plugin. On an error
    /// the old host keeps running.
    pub fn switch_context(&self, context: &str) -> Result<(), HostError> {
        match self {
            Source::Host(running) => {
                let choice = kd_shell::launch::pick(&running.read().live, context);
                let next = HostSlot::start(choice, &running.notify)?;
                let previous = std::mem::replace(&mut *running.write(), next);
                // Stops its threads and its plugin, outside the lock.
                drop(previous);
                running.notify.notify_one();
                Ok(())
            }
            Source::Fixture(fixture) => {
                match fixture.switched.lock() {
                    Ok(mut switched) => switched.push(context.to_string()),
                    Err(poisoned) => poisoned.into_inner().push(context.to_string()),
                }
                Ok(())
            }
        }
    }

    /// The configuration the host runs with, for what is read beside it ([`crate::clusters`]);
    /// `None` for fixed data.
    pub fn live_config(&self) -> Option<LiveConfig> {
        match self {
            Source::Host(running) => Some(running.read().live.clone()),
            Source::Fixture(_) => None,
        }
    }

    /// "Open a kubeconfig file…": opens `path` in the app
    /// ([`LiveConfig::add_kubeconfig_file`]: read alone first, with the loader's
    /// limits; remembered in `preferences.toml` before this returns) and lists the
    /// contexts again, the open one still `current`. Nothing is sent to a cluster. A
    /// refused file changes nothing and gives its code with the path (never its text).
    /// Fixed data lists its own contexts: nothing happens.
    ///
    /// The files are read and parsed on a copy of the configuration, without the lock
    /// of the host: a render never waits for them (the picker calls this off the UI
    /// thread, [`crate::ui::picker::open_file_dialog`]). The new list is put in only if
    /// the list did not change meanwhile (a pick, another file); otherwise it is read
    /// again from the new one. A file refused because its contexts
    /// are listed already (`auth.kubeconfig_no_new_contexts`) reads the list again too:
    /// a launch source created or fixed since the list was read shows its contexts.
    pub fn add_kubeconfig_file(&self, path: &std::path::Path) -> Result<(), (Code, Params)> {
        let Source::Host(running) = self else {
            return Ok(());
        };
        loop {
            let (mut config, seen) = {
                let slot = running.read();
                (slot.live.clone(), Arc::clone(&slot.contexts))
            };
            let (list, refused) = match config.add_kubeconfig_file(path) {
                Ok(list) => (list, None),
                Err(refusal) if refusal.0 == Code::AuthKubeconfigNoNewContexts => {
                    (kd_shell::read_contexts(&config), Some(refusal))
                }
                Err(refusal) => return Err(refusal),
            };
            let mut slot = running.write();
            // Every change of the list puts a new `Arc` in; `seen` keeps the old one
            // alive, so its address is never reused.
            if !Arc::ptr_eq(&slot.contexts, &seen) {
                continue;
            }
            slot.live.added_kubeconfigs = config.added_kubeconfigs;
            slot.kubeconfig = Arc::new(KubeconfigSource::of(&list, config.home.as_deref()));
            slot.contexts = list.contexts.into();
            drop(slot);
            running.notify.notify_one();
            return refused.map_or(Ok(()), Err);
        }
    }

    /// "Ajouter un dossier…" (the banner of a plugin not found): searches the folder
    /// `path` for exec plugins after the `PATH` of the login shell and the `extra_path`
    /// of the settings ([`LiveConfig::add_plugin_folder`]: an existing folder, at most
    /// [`kd_shell::settings::MAX_PLUGIN_FOLDERS`]; remembered in `preferences.toml`
    /// before this returns, so the next host started, a context switch or a relaunch
    /// after a core panic, searches it too), then tells the running host
    /// ([`ConnectionCommand::AddPluginFolder`], the path only): it checks the folder
    /// again and, waiting after a failure, tries again at once. A plugin found there is
    /// a program never approved: the approval dialog shows before it runs. A refused
    /// folder changes nothing and gives its code with the path. Nothing is sent to a
    /// cluster.
    ///
    /// Blocking (the preferences file is written): the folder panel of the banner calls
    /// this off the UI thread ([`crate::ui::banner`]). Fixed data checks the folder with
    /// the same rules, then records the command; the offline window ignores it.
    pub fn add_plugin_folder(&self, path: &Path) -> Result<(), (Code, Params)> {
        match self {
            Source::Host(running) => {
                let mut config = running.read().live.clone();
                config.add_plugin_folder(path)?;
                // Without a preferences writer the folder holds for this run only.
                let mut slot = running.write();
                for folder in config.added_plugin_folders {
                    if !slot.live.added_plugin_folders.contains(&folder) {
                        slot.live.added_plugin_folders.push(folder);
                    }
                }
                drop(slot);
            }
            Source::Fixture(_) => {
                let mut scratch = LiveConfig::new(
                    kd_shell::settings::AppDirs {
                        config: PathBuf::new(),
                        data: PathBuf::new(),
                        cache: PathBuf::new(),
                        logs: PathBuf::new(),
                    },
                    kd_shell::PluginEnv::Fixed(Vec::new()),
                );
                scratch.add_plugin_folder(path)?;
            }
        }
        // An accepted folder is valid UTF-8 (`preferences.toml` keeps it).
        if let Some(path) = path.to_str() {
            let _ = self.answer(ConnectionCommand::AddPluginFolder {
                path: path.to_string(),
            });
        }
        Ok(())
    }

    /// "Forget" in the files box of the picker: `path` is no longer opened in the app
    /// ([`LiveConfig::forget_kubeconfig_file`]: removed from the preferences, the file
    /// on disk never touched) and the contexts are listed again: its rows leave the
    /// picker and the palette. The file of the open context is never forgotten (the
    /// list stays); a host that never read its kubeconfig has none open
    /// ([`Frame::kubeconfig_unread`]). Nothing is sent to a cluster; fixed data and the
    /// offline window: nothing happens.
    ///
    /// Like [`Source::add_kubeconfig_file`], the files are read on a copy of the
    /// configuration, without the lock of the host (the picker calls this off the UI
    /// thread, [`crate::ui::picker::forget_file`]), and the new list is put in only if
    /// the list did not change meanwhile.
    pub fn forget_kubeconfig_file(&self, path: &std::path::Path) {
        let Source::Host(running) = self else {
            return;
        };
        loop {
            let (mut config, seen, unread) = {
                let slot = running.read();
                let unread = kubeconfig_unread(&slot.host.status());
                (slot.live.clone(), Arc::clone(&slot.contexts), unread)
            };
            // The context of a host that never read its kubeconfig is not open: its file
            // may go too. The list read again still marks that context.
            let given = if unread { config.context.take() } else { None };
            let mut list = config.forget_kubeconfig_file(path);
            if given.is_some() {
                config.context = given;
                list = kd_shell::read_contexts(&config);
            }
            let mut slot = running.write();
            if !Arc::ptr_eq(&slot.contexts, &seen) {
                continue;
            }
            slot.live.added_kubeconfigs = config.added_kubeconfigs;
            slot.kubeconfig = Arc::new(KubeconfigSource::of(&list, config.home.as_deref()));
            slot.contexts = list.contexts.into();
            drop(slot);
            running.notify.notify_one();
            return;
        }
    }

    /// The index of the command palette as the host last built it
    /// ([`kd_shell::palette`]). Reads memory only: nothing is sent.
    pub fn palette(&self) -> Arc<kd_shell::palette::PaletteIndex> {
        match self {
            Source::Host(running) => running.read().host.palette().load(),
            Source::Fixture(fixture) => fixture.palette.load(),
        }
    }

    /// The palette opened (`true`: the host keeps its index up to date) or closed.
    /// A flag the engine thread reads at its next tick: nothing is sent to the cluster.
    pub fn want_palette(&self, wanted: bool) {
        match self {
            Source::Host(running) => running.read().host.palette().set_wanted(wanted),
            Source::Fixture(fixture) => fixture.palette.set_wanted(wanted),
        }
    }

    /// The Nodes and the Pods of the Overview, as the host last published them. Reads memory
    /// only.
    pub fn fleet(&self) -> Arc<FleetSnapshot> {
        match self {
            Source::Host(running) => running.read().host.fleet().load(),
            Source::Fixture(fixture) => fixture.fleet.load(),
        }
    }

    /// The Overview is on screen (`true`: the host keeps [`Self::fleet`] up to date) or not. A flag the
    /// engine thread reads at its next tick: nothing is sent to the cluster.
    pub fn want_fleet(&self, wanted: bool) {
        match self {
            Source::Host(running) => running.read().host.fleet().set_wanted(wanted),
            Source::Fixture(fixture) => fixture.fleet.set_wanted(wanted),
        }
    }

    /// Waits until `condition` holds for the host status, at most `timeout` (tests
    /// only; never on the UI thread). A fixture checks its status once.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn wait_for(
        &self,
        timeout: Duration,
        mut condition: impl FnMut(&HostStatus) -> bool,
    ) -> bool {
        match self {
            Source::Host(running) => {
                let deadline = std::time::Instant::now() + timeout;
                loop {
                    if condition(&running.read().host.status()) {
                        return true;
                    }
                    if std::time::Instant::now() >= deadline {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Source::Fixture(fixture) => condition(&fixture.status),
        }
    }
}

/// Wakes the UI once per [`CLOCK_WAKE_INTERVAL`] until the notifier is dropped.
fn spawn_clock_thread(notify: Weak<Notify>) {
    let spawned = std::thread::Builder::new()
        .name("kd-ui-clock".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(CLOCK_WAKE_INTERVAL);
                match notify.upgrade() {
                    Some(notify) => notify.notify_one(),
                    None => return,
                }
            }
        });
    // Without the clock thread, ages only move on when the engine has news.
    drop(spawned);
}

/// The data of one render. Cheap to clone (`Arc`s).
#[derive(Debug, Clone)]
pub struct Frame {
    /// The published Pods view.
    pub pods: Arc<TableSnapshot<PodRow>>,
    /// The published ExternalSecrets view.
    pub external_secrets: Arc<TableSnapshot<ExternalSecretRow>>,
    /// The kinds of the generic browser.
    pub kinds: Arc<KindList>,
    /// The generic table of the open kind.
    pub kind_view: Arc<KindView>,
    /// The Nodes and the Pods of the Overview.
    pub fleet: Arc<FleetSnapshot>,
    /// The CPU and memory that Pods and Nodes use.
    pub usage: Arc<UsageSnapshot>,
    /// A copy of the host status (with the live connection).
    pub status: Arc<HostStatus>,
    /// The host clock: every age and time of the frame uses it.
    pub now: UnixMillis,
    /// The contexts of the picker; the one in use is `current`.
    pub contexts: Arc<[ContextEntry]>,
    /// Where they come from: the kubeconfig files, the reason of an empty list.
    pub kubeconfig: Arc<KubeconfigSource>,
    /// Whether `helm` is on this computer: a release can then be changed.
    pub helm: HelmProgram,
    /// The releases `helm` changes now: one change at a time for each.
    pub changing: Vec<ObjectKey>,
}

/// The releases that `helm` changes now.
fn changing(releases: &ReleaseChanges) -> Vec<ObjectKey> {
    let running = releases.running().into_iter();
    running.map(|operation| operation.release).collect()
}

impl Frame {
    /// The context generation of the newest view of the frame.
    pub fn context_gen(&self) -> u64 {
        self.pods.context_gen.max(self.external_secrets.context_gen)
    }

    /// The generation to send with a command about `table`.
    pub fn generation_for(&self, table: TableId) -> Generation {
        match table {
            TableId::Pods => kd_shell::generation_of(&self.pods),
            TableId::ExternalSecrets => kd_shell::generation_of(&self.external_secrets),
            TableId::Resources => kd_shell::generation_of(&self.kind_view.table),
        }
    }

    /// The current context, if the host has one.
    pub fn current_context(&self) -> Option<&ContextEntry> {
        self.contexts.iter().find(|context| context.current)
    }

    /// Before the first pick: no context is open, no host runs
    /// ([`kd_shell::NoContextHost`]); nothing may be sent.
    pub fn no_context(&self) -> bool {
        self.status.phase == kd_shell::HostPhase::NoContext
    }

    /// The live connection failed before the host could read its kubeconfig
    /// ([`crate::live::kubeconfig_failure`]: not found, invalid, no context): the host
    /// never opened its context (it reports none), so the context marked `current` is
    /// not open: the picker and the palette draw it as any other, its file can be
    /// forgotten, and a pick of it starts a new host, as any other pick does ("Choisir
    /// un fichier…" of the banner, then the picker). "Réessayer" reads the files again
    /// on the same host, the opened files remembered in the preferences included; a
    /// file opened for this run only is seen by a new host alone.
    pub fn kubeconfig_unread(&self) -> bool {
        kubeconfig_unread(&self.status)
    }

    /// The context the app has open: the current one, unless its host never read its
    /// kubeconfig ([`Frame::kubeconfig_unread`]).
    pub fn open_context(&self) -> Option<&ContextEntry> {
        self.current_context().filter(|_| !self.kubeconfig_unread())
    }

    /// The name of the context in use: the one the live connection reports, else the
    /// current context of the list.
    pub fn context_name(&self) -> Option<&str> {
        self.status
            .connection
            .context
            .as_deref()
            .or_else(|| self.current_context().map(|context| context.name.as_str()))
    }
}

/// Whether the live connection of `status` failed before its host could read its
/// kubeconfig ([`Frame::kubeconfig_unread`]).
fn kubeconfig_unread(status: &HostStatus) -> bool {
    matches!(
        &status.connection.state,
        ConnectionState::Failed { failure } if crate::live::kubeconfig_failure(failure.code)
    )
}

/// The answer to `RequestYaml`, kept only while the YAML tab of its object is open
/// (the YAML is never stored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YamlAnswer {
    /// The text.
    Ready {
        /// The object.
        key: ObjectKey,
        /// The read-only text (its `Debug` form shows its length only).
        text: YamlText,
        /// Read in metadata form only: a Secret whose read was refused (403). Otherwise
        /// the YAML of a Secret holds its `data` (base64).
        metadata_only: bool,
    },
    /// The failure.
    Failed {
        /// The object.
        key: ObjectKey,
        /// What failed.
        code: Code,
        /// Its parameters.
        params: Params,
    },
}

impl YamlAnswer {
    /// The object of the answer.
    pub fn key(&self) -> &ObjectKey {
        match self {
            YamlAnswer::Ready { key, .. } | YamlAnswer::Failed { key, .. } => key,
        }
    }
}

/// What narrows the issue list of the Issues screen: the namespaces picked for every
/// list (empty: every namespace), its search ([`kd_api::search`]), and the catalog its
/// titles are searched in (the language of the UI).
#[derive(Debug, Clone, Default)]
pub struct IssueNarrowing {
    /// The namespaces picked for every list.
    pub namespace: kd_api::view::NamespaceFilter,
    /// The text of the search field of the Issues screen.
    pub search: String,
    /// The catalog of the UI.
    pub catalog: kd_catalog::Catalog,
}

impl IssueNarrowing {
    /// The narrowing of `namespace` alone (no search).
    pub fn namespace(namespace: &kd_api::view::NamespaceFilter) -> IssueNarrowing {
        IssueNarrowing {
            namespace: namespace.clone(),
            ..IssueNarrowing::default()
        }
    }

    /// Whether it leaves issues out (a namespace picked, a search).
    pub fn narrows(&self) -> bool {
        !self.namespace.is_all() || !self.search.trim().is_empty()
    }
}

/// Two narrowings are the same when their namespaces, search and language are (the
/// time zone of the catalog does not change a title).
impl PartialEq for IssueNarrowing {
    fn eq(&self, other: &Self) -> bool {
        self.namespace == other.namespace
            && self.search == other.search
            && self.catalog.locale() == other.catalog.locale()
    }
}

/// What the UI learned from the engine events (chain, ESO summary, notices).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostData {
    /// The last "Why?" chain received.
    pub chain: Option<Box<ChainDocument>>,
    /// The last ESO KPIs.
    pub eso_kpis: Option<EsoKpis>,
    /// The last ESO segments.
    pub eso_segments: Option<EsoSegments>,
    /// The last notices, oldest first, at most [`MAX_NOTICES`].
    pub notices: Vec<(Code, Params)>,
    /// How many `Resync` events arrived (the views are read again at each render anyway).
    pub resyncs: u64,
    /// The last detail received.
    pub detail: Option<Box<DetailView>>,
    /// The YAML of the open YAML tab.
    pub yaml: Option<Arc<YamlAnswer>>,
    /// The lines and state of the log session.
    pub logs: SharedLogs,
    /// The generation filter.
    pub filter: EventFilter,
    /// The context generation of the views at the last [`HostData::note_context`].
    pub seen_context_gen: Option<u64>,
    /// The protected actions: the dialog, the verdict, the exec and delete toasts and
    /// banners (see [`crate::protected`]).
    pub protected: crate::protected::ProtectedData,
    /// The values of the Secret open in the detail, or their read (see
    /// [`crate::secret_values`]; their `Debug` form hides them).
    pub secret_values: Option<crate::secret_values::SecretValuesData>,
    /// The content of the Helm release open in the detail, or its read (see
    /// [`crate::helm`]; its `Debug` form hides it).
    pub release: Option<crate::helm::ReleaseData>,
    /// The versions of the Deployment open in the detail (see [`crate::rollout`]).
    pub rollout: Option<crate::rollout::RolloutData>,
    /// The analyses and the versions of the Rollout of Argo Rollouts open in the detail (see
    /// [`crate::argo_rollout`]).
    pub rollout_runs: Option<crate::argo_rollout::RunsData>,
    /// The way of a request to the Service or from the Ingress open in the detail (see
    /// [`crate::reach`]).
    pub reach: Option<crate::reach::ReachData>,
    /// What keeps the object open in the detail, when it is being deleted (see
    /// [`crate::deletion`]).
    pub deletion: Option<crate::deletion::DeletionData>,
    /// The road of a scale-up of the object open in the detail (see [`crate::scaling`]).
    pub scaling: Option<crate::scaling::ScalingData>,
    /// The past of the CPU and memory of the object open in the detail (see
    /// [`crate::usage_history`]).
    pub usage_history: Option<crate::usage_history::HistoryData>,
    /// The last charts the host was asked for: context generation and what they show
    /// ([`crate::usage_history::due`]).
    pub usage_history_sent: Option<(u64, crate::usage_history::Asked)>,
    /// How full the volumes of the claims are (see [`crate::volume_usage`]).
    pub volumes: Option<crate::volume_usage::VolumesData>,
    /// The last claims the host was asked for: context generation and what shows
    /// ([`crate::volume_usage::due`]).
    pub volumes_sent: Option<(u64, crate::volume_usage::Asked)>,
    /// The Prometheus the host was last told to watch the volumes with: context generation and
    /// Service ([`crate::volume_usage::watch_due`]).
    pub volumes_watched: Option<(u64, Option<kd_api::usage_history::PrometheusTarget>)>,
    /// The Services that look like a Prometheus, as last listed (see
    /// [`crate::prometheus_setting`]).
    pub prometheus_search: Option<kd_api::usage_history::PrometheusSearch>,
    /// The Secret whose full YAML was dropped because it changed or the connection
    /// ended: its YAML tab, if still open, asks again
    /// ([`crate::secret_values::yaml_again`]).
    pub yaml_dropped: Option<ObjectKey>,
    /// The port-forward dialog of the host and its verdict (see [`crate::port_forward`]).
    pub port_forward: crate::port_forward::PortForwardData,
    /// The last dashboard summary (`OverviewUpdated`).
    pub overview_summary: Option<Box<kd_api::OverviewSummary>>,
    /// The last dashboard history (`OverviewSeriesUpdated`), of the range last asked.
    pub overview_series: Option<Box<kd_api::OverviewSeries>>,
    /// The last 24 h history of the ExternalSecrets (`EsoHistoryUpdated`), for the
    /// "24 h" column of the ESO table.
    pub eso_history: Option<Box<kd_api::charts::EsoHistory>>,
    /// The last `SubscribeOverview` sent: context generation and range
    /// ([`crate::overview::subscription_due`]).
    pub overview_sent: Option<(u64, kd_api::OverviewRange)>,
    /// The last issue list (`IssuesUpdated`), of every namespace: the count of the
    /// sidebar entry. The Issues screen reads [`HostData::shown_issues`].
    pub issues: Option<Box<kd_api::IssueList>>,
    /// What `issues_narrowed` was computed for ([`HostData::narrow_issues`]): the
    /// namespaces picked for every list, the search of the Issues screen, the language.
    pub issues_narrowing: IssueNarrowing,
    /// The issues of `issues` narrowed by `issues_narrowing`
    /// ([`crate::issues::narrowed`]), computed once per list or change, not per render;
    /// `None` when nothing narrows them.
    pub issues_narrowed: Option<Box<kd_api::IssueList>>,
    /// What the host cut from `issues` ([`crate::issues::HostCut`]), while
    /// `issues_narrowing` narrows it: the narrowed tabs it cut say so. Nothing cut
    /// otherwise.
    pub issues_cut: crate::issues::HostCut,
    /// The context generation of the `SubscribeIssues` in force
    /// ([`crate::issues::subscription`]), `None` before the first pick.
    pub issues_sent: Option<u64>,
    /// The last page of what changed (`ChangesUpdated`), while it is open.
    pub changes: Option<Box<kd_api::ChangeList>>,
    /// The question of the page of what changed in force, with its context generation
    /// ([`crate::changes::subscription`]).
    pub changes_sent: Option<(u64, kd_api::ChangeQuery)>,
    /// The last answer of the page of the access rights (`AccessUpdated`), kept once the page
    /// is closed: coming back shows it at once.
    pub access: Option<Box<kd_api::access::AccessReport>>,
    /// The question of that page in force, with its context generation
    /// ([`crate::access::subscription`]).
    pub access_sent: Option<(u64, kd_api::access::AccessQuery)>,
    /// What the page "Right-sizing" shows (`SizingUpdated`), kept once the page is closed.
    pub sizing: Option<Box<kd_api::sizing::SizingReport>>,
    /// What that page asked last, with its context generation
    /// ([`crate::sizing::subscription`]).
    pub sizing_sent: Option<(u64, crate::sizing::Asked)>,
    /// The last answer of the page "Who can talk to whom" (`TalkUpdated`), kept once the page is
    /// closed: coming back shows it at once.
    pub talk: Option<Box<kd_api::talk::TalkReport>>,
    /// The question of that page in force, with its context generation
    /// ([`crate::talk::subscription`]).
    pub talk_sent: Option<(u64, kd_api::talk::TalkQuery)>,
    /// The last answer of the page "Before an upgrade" (`UpgradeUpdated`), kept once the page is
    /// closed: coming back shows it at once.
    pub upgrade: Option<Box<kd_api::upgrade::UpgradeReport>>,
    /// The question of that page in force ([`crate::upgrade::subscription`]).
    pub upgrade_sent: Option<crate::upgrade::Sent>,
    /// What the incident report is written with (`IncidentUpdated`): of the report whose
    /// number it carries.
    pub incident: Option<Box<kd_api::incident::IncidentFacts>>,
    /// The report the host was asked for last, with its context generation
    /// ([`crate::incident::due`]).
    pub incident_sent: Option<(u64, u64)>,
    /// What the page "Compare" has on its two sides (`CompareUpdated`), kept once the page is
    /// closed: coming back shows it at once.
    pub compare: Option<Box<kd_api::compare::CompareReport>>,
    /// The two sides that page asked about last ([`crate::compare::subscription`]).
    pub compare_sent: Option<crate::compare::Sent>,
    /// The last answer of the page "Scan results" (`ScansUpdated`), kept once the page is
    /// closed: coming back shows it at once.
    pub scans: Option<Box<kd_api::scans::ScansReport>>,
    /// What that page asked last, with its context generation
    /// ([`crate::scans::subscription`]).
    pub scans_sent: Option<(u64, crate::scans::Asked)>,
    /// The last answer of the page "Compliance" (`ComplianceUpdated`), kept once the page is
    /// closed: coming back shows it at once.
    pub compliance: Option<Box<kd_api::compliance::ComplianceReport>>,
    /// What that page asked last, with its context generation
    /// ([`crate::compliance::subscription`]).
    pub compliance_sent: Option<(u64, crate::compliance::Asked)>,
    /// What the scanners say of the object of the tab "Scans" (`WorkloadScansUpdated`).
    pub workload_scans: Option<Box<kd_api::scans::WorkloadScans>>,
    /// The object that tab asked about last ([`crate::scans::tab::subscription`]).
    pub workload_scans_sent: Option<crate::scans::tab::Sent>,
    /// The conversation of the cluster assistant in this context ([`crate::assistant`]):
    /// reset with the rest on a context switch.
    pub assistant: crate::assistant::AssistantView,
    /// The terminal the host opened the login command in ("Lancer dans un terminal"),
    /// for "Ouvert dans Terminal" next to the button. Forgotten at the next change of
    /// the connection state: the note belongs to the failure on screen.
    pub login_opened: Option<String>,
}

impl HostData {
    /// Applies one event, unless it is stale. `context_gen` is the context generation of
    /// the views the UI loaded after draining the events. Returns whether it was applied.
    pub fn apply(&mut self, message: EventMessage, context_gen: u64) -> bool {
        if !self.filter.accept(&message, context_gen) {
            return false;
        }
        match message.body {
            // The generic browser is read from its cells at each render.
            Event::ViewPublished { .. } | Event::KindsUpdated | Event::KindTableUpdated { .. } => {}
            Event::OverviewUpdated { summary } => self.overview_summary = Some(summary),
            Event::OverviewSeriesUpdated { series } => self.overview_series = Some(series),
            Event::EsoHistoryUpdated { history } => self.eso_history = Some(history),
            Event::IssuesUpdated { issues } => {
                self.issues = Some(issues);
                self.narrow_issues_again();
            }
            Event::ChangesUpdated { changes } => self.changes = Some(changes),
            Event::AccessUpdated { report } => self.access = Some(report),
            Event::SizingUpdated { report } => self.sizing = Some(report),
            Event::TalkUpdated { report } => self.talk = Some(report),
            Event::UpgradeUpdated { report } => self.upgrade = Some(report),
            Event::CompareUpdated { report } => self.compare = Some(report),
            Event::IncidentUpdated { facts } => self.incident = Some(facts),
            Event::ScansUpdated { report } => self.scans = Some(report),
            Event::ComplianceUpdated { report } => self.compliance = Some(report),
            Event::WorkloadScansUpdated { scans } => self.workload_scans = Some(scans),
            Event::Resync { .. } => self.resyncs += 1,
            Event::ChainUpdated { chain } => self.chain = Some(chain),
            Event::EsoSummaryUpdated { kpis, segments } => {
                self.eso_kpis = Some(kpis);
                self.eso_segments = Some(segments);
            }
            Event::Notice { code, params } => {
                self.notices.push((code, params));
                if self.notices.len() > MAX_NOTICES {
                    self.notices.remove(0);
                }
            }
            // The live connection is read from `HostStatus::connection` (v0.1 live host);
            // only what "Lancer dans un terminal" gave comes as an event alone.
            Event::Connection { change } => self.connection_change(change),
            Event::DetailUpdated { detail } => {
                self.protected.note_detail(Some(&detail));
                self.detail = Some(detail);
            }
            Event::YamlReady {
                key,
                text,
                metadata_only,
            } => {
                self.yaml = Some(Arc::new(YamlAnswer::Ready {
                    key,
                    text,
                    metadata_only,
                }));
            }
            event @ (Event::ConfirmationRequired { .. }
            | Event::ConfirmationRejected { .. }
            | Event::ActionUnavailable { .. }
            | Event::ShellOpened { .. }
            | Event::FileSending { .. }
            | Event::ReleaseChanging { .. }
            | Event::ExecLaunched { .. }
            | Event::ExecCopied { .. }
            | Event::ExecUnavailable { .. }
            | Event::ExecFailed { .. }
            | Event::DeleteRequested { .. }
            | Event::DeleteFailed { .. }
            | Event::EditRejected { .. }
            | Event::EditApplied { .. }
            | Event::EditFailed { .. }
            | Event::WriteApplied { .. }
            | Event::WriteFailed { .. }) => self.protected.apply(event),
            event @ (Event::GroupConfirmationRequired { .. }
            | Event::GroupUnavailable { .. }
            | Event::GroupRejected { .. }
            | Event::GroupProgressed { .. }
            | Event::GroupFinished { .. }) => self.protected.apply_group(event),
            event @ (Event::CreateRejected { .. }
            | Event::CreateConfirmationRequired { .. }
            | Event::CreateProgressed { .. }
            | Event::CreateFinished { .. }) => self.protected.apply_create(event),
            event @ (Event::SecretValuesShown { .. }
            | Event::SecretValuesFailed { .. }
            | Event::SecretValuesHidden { .. }) => {
                if let Some(key) = crate::secret_values::apply(&mut self.secret_values, event) {
                    self.drop_full_yaml(&key);
                }
            }
            event @ (Event::ReleaseShown { .. }
            | Event::ReleaseFailed { .. }
            | Event::ReleaseHidden { .. }) => crate::helm::apply(&mut self.release, event),
            event @ Event::RolloutUpdated { .. } => {
                crate::rollout::apply(&mut self.rollout, event);
            }
            event @ Event::RolloutRunsUpdated { .. } => {
                crate::argo_rollout::apply(&mut self.rollout_runs, event);
            }
            event @ Event::ReachUpdated { .. } => crate::reach::apply(&mut self.reach, event),
            event @ Event::DeletionUpdated { .. } => {
                crate::deletion::apply(&mut self.deletion, event);
            }
            event @ Event::ScalingUpdated { .. } => {
                crate::scaling::apply(&mut self.scaling, event);
            }
            event @ Event::UsageHistoryUpdated { .. } => {
                crate::usage_history::apply(&mut self.usage_history, event);
            }
            event @ Event::VolumesUpdated { .. } => {
                crate::volume_usage::apply(&mut self.volumes, event);
            }
            Event::PrometheusFound { search } => self.prometheus_search = Some(search),
            event @ (Event::PortForwardConfirmation { .. }
            | Event::PortForwardRejected { .. }
            | Event::PortForwardStarted { .. }) => {
                if let Some((code, params)) = self.port_forward.apply(event) {
                    self.protected.show_reason(code, params);
                }
            }
            Event::PortForwardUnavailable { code, params, .. } => {
                self.protected.forward_unavailable(code, params);
            }
            // The conversation of the assistant panel: a proposal is only a card.
            event @ (Event::AssistantStarted { .. }
            | Event::AssistantText { .. }
            | Event::AssistantTool { .. }
            | Event::AssistantProposal { .. }
            | Event::AssistantTurnEnded { .. }
            | Event::AssistantTested { .. }) => self.assistant.apply(event),
            Event::YamlFailed { key, code, params } => {
                self.yaml = Some(Arc::new(YamlAnswer::Failed { key, code, params }));
            }
            Event::LogState {
                session,
                target,
                state,
            } => self.logs.write().apply_state(session, &target, state),
            Event::LogPods {
                session,
                target,
                pods,
            } => self.logs.write().apply_pods(session, &target, pods),
            Event::LogLines {
                session,
                target,
                lines,
                dropped,
            } => self
                .logs
                .write()
                .apply_lines(session, &target, lines, dropped),
        }
        true
    }

    /// The Secret `key` changed, or the connection ended: its full YAML (its values in
    /// base64) goes too, and its YAML tab, if still open, asks again. The metadata of a
    /// refused read stays.
    fn drop_full_yaml(&mut self, key: &ObjectKey) {
        let full = matches!(
            self.yaml.as_deref(),
            Some(YamlAnswer::Ready {
                key: shown,
                metadata_only: false,
                ..
            }) if shown == key
        );
        if full {
            self.yaml = None;
            self.yaml_dropped = Some(key.clone());
        }
    }

    /// Folds a change of the connection: the outcome of "Lancer dans un terminal" (a
    /// terminal opened: the note next to the button; the command copied or not, or the
    /// script failed: the toast or banner of an exec), and a new state, which forgets
    /// the note.
    fn connection_change(&mut self, change: ConnectionEvent) {
        match change {
            ConnectionEvent::LoginInTerminal { outcome } => match outcome {
                LoginTerminalOutcome::Launched { terminal } => {
                    self.login_opened = Some(terminal);
                }
                other => {
                    self.login_opened = None;
                    self.protected.login_not_opened(other);
                }
            },
            ConnectionEvent::StateChanged { .. } => self.login_opened = None,
            ConnectionEvent::ApprovalRequested { .. }
            | ConnectionEvent::IdentityChecked { .. }
            | ConnectionEvent::AccessLimited { .. } => {}
        }
    }

    /// The issue list the Issues screen shows: the issues in the namespaces picked for
    /// every list that hold its search, or all of them.
    pub fn shown_issues(&self) -> Option<&kd_api::IssueList> {
        if self.issues_narrowing.narrows() {
            self.issues_narrowed.as_deref()
        } else {
            self.issues.as_deref()
        }
    }

    /// Narrows the issue list by `narrowing`, when it is not what it was narrowed by.
    /// Returns whether it changed.
    pub fn narrow_issues(&mut self, narrowing: &IssueNarrowing) -> bool {
        if self.issues_narrowing == *narrowing {
            return false;
        }
        self.issues_narrowing = narrowing.clone();
        self.narrow_issues_again();
        true
    }

    /// Narrows the issues again, after a new list.
    pub(crate) fn narrow_issues_again(&mut self) {
        let narrowing = &self.issues_narrowing;
        (self.issues_narrowed, self.issues_cut) = match &self.issues {
            Some(list) if narrowing.narrows() => (
                Some(Box::new(crate::issues::narrowed(
                    list,
                    &narrowing.namespace,
                    &narrowing.search,
                    &narrowing.catalog,
                ))),
                crate::issues::HostCut::of(list),
            ),
            _ => (None, crate::issues::HostCut::default()),
        };
    }

    /// Records the context generation of the views the UI just loaded; returns whether
    /// it changed since the last call. A change means the engine was rebuilt (the live
    /// host moved to the partition of the identity): the commands the UI sent just
    /// before, and the answers the host sent just before, were dropped as stale. What the
    /// engine before told goes, for it may have been read by another user; only what the
    /// user did and what the app says of itself stays.
    pub fn note_context(&mut self, context_gen: u64) -> bool {
        let changed = self
            .seen_context_gen
            .is_some_and(|seen| seen != context_gen);
        self.seen_context_gen = Some(context_gen);
        if changed {
            let before = std::mem::take(self);
            before.logs.write().expect_new_session();
            *self = HostData {
                notices: before.notices,
                resyncs: before.resyncs,
                logs: before.logs,
                filter: before.filter,
                seen_context_gen: before.seen_context_gen,
                protected: before.protected,
                port_forward: before.port_forward,
                issues_narrowing: before.issues_narrowing,
                assistant: before.assistant,
                login_opened: before.login_opened,
                ..HostData::default()
            };
            self.protected.close_questions();
            self.protected.note_detail(None);
        }
        changed
    }

    /// After an engine rebuild ([`HostData::note_context`]), what the open detail asks
    /// again, since its commands or their answers may have been dropped: the detail
    /// itself (`OpenDetail`), its files, the YAML of an open YAML tab not received yet
    /// (`RequestYaml`), and a log session that never answered (its `StartLogs` is made
    /// pending again: [`crate::logs::start_pending_logs`]). Returns the commands to send.
    pub fn reopen_detail(&self, ui: &mut UiState) -> Vec<Command> {
        // A drawer whose `OpenDetail` still waits ([`crate::state::DetailUi::due`]) asks
        // once it is due.
        let Some(detail) = ui.detail.as_mut().filter(|detail| detail.due.is_none()) else {
            return Vec::new();
        };
        detail.files.leave();
        let key = detail.key.clone();
        let mut commands = vec![Command::OpenDetail { key: key.clone() }];
        let yaml_received = self
            .yaml
            .as_deref()
            .is_some_and(|answer| answer.key() == &key);
        if detail.tab == kd_api::detail::DetailTab::Yaml && !yaml_received {
            detail.yaml_requested = true;
            commands.push(Command::RequestYaml { key });
        }
        let logs_answered = {
            let buffer = self.logs.read();
            buffer.state.is_some() && crate::logs::belongs_to(&buffer, detail)
        };
        if detail.logs.container.is_some() && !logs_answered {
            detail.logs.start_pending = true;
        }
        commands
    }

    /// Forgets what the UI no longer shows: the detail of an object that is not open (nor
    /// in the pane of the Issues screen), the YAML text once its tab is left (it is never
    /// kept longer), and the log lines of a closed detail.
    pub fn prune_detail(&mut self, ui: &UiState) {
        let open = ui.detail.as_ref();
        // The detail `w` asked for on the Issues screen (an Application, a Certificate).
        let issue = ui
            .issues
            .detail_sent
            .as_ref()
            .filter(|_| ui.screen == crate::state::Screen::Issues);
        if self.detail.as_ref().is_some_and(|detail| {
            open.is_none_or(|state| state.key != detail.key) && issue != Some(&detail.key)
        }) {
            self.detail = None;
            self.protected.note_detail(None);
        }
        let yaml_wanted = |answer: &YamlAnswer| {
            open.is_some_and(|state| {
                state.tab == kd_api::detail::DetailTab::Yaml
                    && state.yaml_requested
                    && answer.key() == &state.key
            })
        };
        if self
            .yaml
            .as_deref()
            .is_some_and(|answer| !yaml_wanted(answer))
        {
            self.yaml = None;
        }
        let logs_kept = {
            let buffer = self.logs.read();
            match open {
                Some(state) => crate::logs::belongs_to(&buffer, state),
                None => buffer.target.is_none() && buffer.is_empty(),
            }
        };
        if !logs_kept {
            self.logs.write().expect_new_session();
        }
    }
}

/// Drops stale messages (kd-api `messages` rule).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventFilter {
    context_gen: u64,
    pods_view_gen: u64,
    external_secrets_view_gen: u64,
    resources_view_gen: u64,
}

impl EventFilter {
    /// Whether `message` must be applied. A message whose context generation is not the
    /// current one is dropped; a view notification whose `view_gen` is not newer than
    /// the last one applied for its table is dropped.
    pub fn accept(&mut self, message: &EventMessage, context_gen: u64) -> bool {
        if context_gen != self.context_gen {
            // A new context: view generations start over.
            *self = EventFilter {
                context_gen,
                ..EventFilter::default()
            };
        }
        if message.generation.context_gen != context_gen {
            return false;
        }
        let Event::ViewPublished { table } = &message.body else {
            return true;
        };
        let last = match table {
            TableId::Pods => &mut self.pods_view_gen,
            TableId::ExternalSecrets => &mut self.external_secrets_view_gen,
            TableId::Resources => &mut self.resources_view_gen,
        };
        if message.generation.view_gen <= *last {
            return false;
        }
        *last = message.generation.view_gen;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(context_gen: u64, view_gen: u64, body: Event) -> EventMessage {
        EventMessage {
            generation: Generation {
                context_gen,
                view_gen,
            },
            body,
        }
    }

    fn published(context_gen: u64, view_gen: u64) -> EventMessage {
        message(
            context_gen,
            view_gen,
            Event::ViewPublished {
                table: TableId::Pods,
            },
        )
    }

    #[test]
    fn older_view_notifications_are_dropped() {
        let mut filter = EventFilter::default();
        assert!(filter.accept(&published(1, 3), 1));
        assert!(!filter.accept(&published(1, 3), 1));
        assert!(!filter.accept(&published(1, 2), 1));
        assert!(filter.accept(&published(1, 4), 1));
    }

    #[test]
    fn messages_of_another_context_are_dropped() {
        let mut data = HostData::default();
        let notice = |context_gen| {
            message(
                context_gen,
                0,
                Event::Notice {
                    code: Code::WatchMetadataUnsupported,
                    params: Params::new(),
                },
            )
        };
        assert!(!data.apply(notice(1), 2));
        assert!(data.apply(notice(2), 2));
        assert_eq!(data.notices.len(), 1);
    }

    #[test]
    fn a_new_context_starts_the_view_generations_over() {
        let mut filter = EventFilter::default();
        assert!(filter.accept(&published(1, 40), 1));
        assert!(filter.accept(&published(2, 1), 2));
    }

    #[test]
    fn commands_carry_the_generation_of_the_shown_view() {
        let source = Source::fixture(crate::fixture::screen_two());
        let frame = source.frame();
        let command = Command::Reorder {
            table: TableId::Pods,
        };
        source
            .send(frame.generation_for(TableId::Pods), command.clone())
            .unwrap();
        let Source::Fixture(fixture) = &source else {
            panic!("a fixture source");
        };
        let expected = Generation {
            context_gen: 1,
            view_gen: 42,
        };
        assert_eq!(fixture.sent_commands(), vec![(expected, command)]);
        assert_eq!(frame.context_gen(), 1);
    }

    #[test]
    fn detail_events_are_kept_only_while_shown() {
        use crate::state::DetailUi;
        use kd_api::detail::{DetailTab, LogLine, LogState};

        let pod = crate::fixture::detail_pod();
        let mut data = HostData::default();
        let detail = Event::DetailUpdated {
            detail: Box::new(crate::fixture::pod_detail()),
        };
        assert!(data.apply(message(1, 0, detail), 1));
        let yaml = Event::YamlReady {
            key: pod.clone(),
            text: YamlText::new("kind: Pod\n".to_string()),
            metadata_only: false,
        };
        assert!(data.apply(message(1, 0, yaml), 1));
        let target = crate::logs::target(&pod, "app", false);
        let lines = Event::LogLines {
            session: 2,
            target: target.clone(),
            lines: vec![LogLine {
                seq: 1,
                at: None,
                text: "ready".to_string(),
                truncated: false,
                pod: None,
            }],
            dropped: 0,
        };
        assert!(data.apply(message(1, 0, lines), 1));
        let state = Event::LogState {
            session: 2,
            target,
            state: LogState::Streaming,
        };
        assert!(
            !data.apply(message(0, 0, state.clone()), 1),
            "another context"
        );
        assert!(data.apply(message(1, 0, state), 1));
        assert_eq!(data.logs.read().state, Some(LogState::Streaming));

        // The YAML tab is open: everything stays.
        let mut ui = UiState::default();
        let mut open = DetailUi::new(pod.clone(), DetailTab::Yaml, crate::state::Region::Table);
        open.yaml_requested = true;
        ui.detail = Some(open);
        data.prune_detail(&ui);
        assert!(data.detail.is_some() && data.yaml.is_some());
        assert_eq!(data.logs.read().len(), 1);

        // Another tab: the YAML text goes.
        if let Some(detail) = ui.detail.as_mut() {
            detail.tab = DetailTab::Logs;
        }
        data.prune_detail(&ui);
        assert!(data.yaml.is_none());
        assert!(data.detail.is_some());

        // Closed: the detail and the lines go.
        ui.detail = None;
        data.prune_detail(&ui);
        assert!(data.detail.is_none());
        assert!(data.logs.read().is_empty());
        let debug = format!("{data:?}");
        assert!(!debug.contains("ready"), "no log text in Debug");
    }

    /// The object of the detail left the cluster, then came back, or another one is shown.
    #[test]
    fn an_object_is_gone_as_long_as_its_detail_says_so() {
        use kd_api::detail::DetailPresence;

        let detail = |presence: DetailPresence| {
            let mut detail = crate::fixture::pod_detail();
            detail.presence = presence;
            Box::new(detail)
        };
        let mut data = HostData::default();
        let mut shows = |presence: DetailPresence| {
            let event = Event::DetailUpdated {
                detail: detail(presence),
            };
            assert!(data.apply(message(1, 0, event), 1));
            data.protected.gone.clone()
        };
        let gone = DetailPresence::Deleted { at: 1_000 };
        assert_eq!(shows(gone), Some(crate::fixture::detail_pod()));
        assert_eq!(shows(DetailPresence::Present), None);
        assert!(shows(gone).is_some());
        data.prune_detail(&UiState::default());
        assert_eq!(data.protected.gone, None, "the detail is closed");
    }

    #[test]
    fn after_a_rebuild_the_open_detail_asks_again_for_what_it_waits_for() {
        use kd_api::detail::{DetailTab, LogState};

        use crate::state::{DetailUi, Region};

        let pod = ObjectKey::namespaced(kd_api::Kind::Pod, "payments", "api-0");
        let mut data = HostData::default();
        assert!(!data.note_context(1), "the first context is not a change");
        assert!(!data.note_context(1));

        // No detail open: nothing to ask.
        let mut ui = UiState::default();
        assert!(data.note_context(2));
        assert!(data.reopen_detail(&mut ui).is_empty());

        // The YAML tab waits for its text, the logs never answered.
        let mut detail = DetailUi::new(pod.clone(), DetailTab::Yaml, Region::Table);
        detail.yaml_requested = true;
        detail.logs.container = Some("app".to_string());
        ui.detail = Some(detail);
        let commands = data.reopen_detail(&mut ui);
        assert_eq!(
            commands,
            [
                Command::OpenDetail { key: pod.clone() },
                Command::RequestYaml { key: pod.clone() },
            ]
        );
        let detail = ui
            .detail
            .as_ref()
            .map(|detail| (detail.yaml_requested, detail.logs.start_pending));
        assert_eq!(detail, Some((true, true)));
        // The new engine holds no Pod yet: the log is asked for all the same.
        let mut empty = crate::fixture::pod_detail();
        empty.key = pod.clone();
        empty.presence = kd_api::detail::DetailPresence::NotFound;
        empty.summary = kd_api::detail::DetailSummary::Empty;
        let asked = crate::logs::start_pending_logs(&mut ui, Some(&empty));
        assert!(
            matches!(asked, Some(Command::StartLogs { .. })),
            "{asked:?}"
        );

        // The YAML arrived and the session answered: only the detail is asked again.
        data.yaml = Some(Arc::new(YamlAnswer::Ready {
            key: pod.clone(),
            text: YamlText::new("kind: Pod\n".to_string()),
            metadata_only: false,
        }));
        let target = crate::logs::target(&pod, "app", false);
        data.logs
            .write()
            .apply_state(1, &target, LogState::Streaming);
        if let Some(detail) = ui.detail.as_mut() {
            detail.logs.start_pending = false;
        }
        assert_eq!(
            data.reopen_detail(&mut ui),
            [Command::OpenDetail { key: pod.clone() }]
        );
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.logs.start_pending),
            Some(false)
        );
    }

    /// Another user signed in: what the first one read is not on the screen any more, and every
    /// page asks again. What the user did stays.
    #[test]
    fn a_new_engine_leaves_nothing_of_what_the_last_one_told() {
        use kd_api::access::{AccessQuery, AccessQuestion, AccessReport};
        use kd_api::detail::{DetailTab, LogState};

        use crate::state::{DetailUi, Region};

        let pod = crate::fixture::detail_pod();
        let mut data = HostData::default();
        data.note_context(1);
        let query = AccessQuery::Who {
            question: AccessQuestion::ReadSecrets,
            namespaces: Vec::new(),
        };
        let report = AccessReport {
            query: query.clone(),
            reading: false,
            read_at: Some(1),
            gaps: Vec::new(),
            answer: None,
            accounts: Vec::new(),
            you: None,
        };
        for event in [
            Event::DetailUpdated {
                detail: Box::new(crate::fixture::pod_detail()),
            },
            Event::YamlReady {
                key: pod.clone(),
                text: YamlText::new("kind: Pod\n".to_string()),
                metadata_only: false,
            },
            Event::AccessUpdated {
                report: Box::new(report),
            },
            Event::Notice {
                code: Code::WatchEsoAbsent,
                params: Params::new(),
            },
        ] {
            assert!(data.apply(message(1, 0, event), 1));
        }
        data.access_sent = Some((1, query));
        let popup = crate::protected::fixture::exec_confirmation(1);
        data.protected.confirmation = Some(Box::new(popup));
        let target = crate::logs::target(&pod, "app", false);
        data.logs
            .write()
            .apply_state(1, &target, LogState::Streaming);
        let kept = data.clone();
        assert!(!data.note_context(1));
        assert_eq!(data, kept);

        assert!(data.note_context(2));
        assert!(data.detail.is_none() && data.yaml.is_none());
        assert!(data.access.is_none() && data.access_sent.is_none());
        assert!(data.protected.confirmation.is_none());
        assert_eq!(data.logs.read().state, None);
        assert_eq!(data.notices.len(), 1);
        data.logs.write().apply_state(1, &target, LogState::Ended);
        assert_eq!(data.logs.read().state, None, "of the session before");

        let mut ui = UiState::default();
        let mut detail = DetailUi::new(pod.clone(), DetailTab::Yaml, Region::Table);
        detail.yaml_requested = true;
        detail.files.open = true;
        ui.detail = Some(detail);
        assert_eq!(
            data.reopen_detail(&mut ui),
            [
                Command::OpenDetail { key: pod.clone() },
                Command::RequestYaml { key: pod },
            ]
        );
        assert!(ui.detail.is_some_and(|detail| !detail.files.open));
    }

    #[test]
    fn only_the_last_notices_are_kept() {
        let mut data = HostData::default();
        for _ in 0..(MAX_NOTICES + 3) {
            data.apply(
                message(
                    1,
                    0,
                    Event::Notice {
                        code: Code::WatchMetadataUnsupported,
                        params: Params::new(),
                    },
                ),
                1,
            );
        }
        assert_eq!(data.notices.len(), MAX_NOTICES);
    }
}
