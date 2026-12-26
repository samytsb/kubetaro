//! The live host (v0.1): the kd-core engine fed by a real context.
//!
//! A UI holds a [`Host`]: a [`LiveHost`] on a context, or a [`NoContextHost`] before a
//! pick. Both give the same [`ViewCell`]s, the same [`EventReceiver`] and
//! [`CommandSender`], the same [`HostStatus`] and the context list, so the screens do not
//! change ([`crate::host`] describes the handles).
//! The connection is in [`HostStatus::connection`] and in
//! [`kd_api::Event::Connection`] events; the UI answers with
//! [`kd_api::Command::Connection`] (approve an exec plugin, cancel, retry, open the
//! login command of a failure in a terminal, add a folder to search for exec plugins).
//!
//! # What happens at start
//!
//! [`LiveHost::start`] reads the kubeconfig files (no network), picks the context,
//! opens the store partition the previous session used for it and publishes its
//! snapshot: the first frame shows the cache. Then, in the background, on the `kd-io`
//! thread (a tokio runtime that only does I/O):
//!
//! 1. the environment of exec plugins is read (login shell, 3 s at most) and the
//!    partition key is computed again with it; a different key is the "identité
//!    différente" path;
//! 2. an exec plugin that was never approved waits for the user
//!    ([`kd_api::ConnectionEvent::ApprovalRequested`]); it never runs unapproved;
//! 3. credentials are obtained (plugin stderr, URL and device code shown live, with
//!    "Annuler"); a failure shows its code with the re-login command and "Réessayer";
//!    the login command of aws, gcloud or az opens in the system terminal on "Lancer
//!    dans un terminal" (never by itself), and the user then clicks "Réessayer"; a
//!    plugin not found offers "Ajouter un dossier…": the folder picked is searched too
//!    (after the `PATH` and `extra_path`, remembered in the preferences), the host tries
//!    again at once, and the approval of step 2 asks for the program found there;
//! 4. SelfSubjectReview confirms the identity; the store moves to the sub-partition of
//!    that identity, hiding a cache that belonged to another one;
//! 5. the watches start: Pods, ExternalSecrets, SecretStores, ClusterSecretStores, the
//!    two filtered Event watches, and the Secret and ConfigMap metadata of the
//!    namespaces that hold ExternalSecrets (or the selected Pod). Initial lists stream
//!    in with their progress (at most six at once, the Pods first). A refused
//!    cluster-wide watch falls back to per-namespace watches, within the namespace
//!    cap.
//!
//! The engine runs on the `kd-engine` thread: it consumes the watch events as deltas,
//! so freshness ("possiblement périmé" after an error or 3 minutes of silence) comes
//! from the rules of the engine.
//!
//! # Before a pick
//!
//! `main` applies the launch rule ([`crate::launch::plan`]), which gives either a live
//! host on a named context (the `--context` flag, or the kubeconfig's
//! `current-context` once the first launch is over) or a [`NoContextHost`]: the context
//! list and nothing else (no thread, no exec plugin, no request, no store). A pick then starts a live
//! host exactly as `--context NAME` does ([`crate::launch::pick`]). Every live host
//! records the context it opens in the preferences before its start returns, when its
//! auth is supported ([`LiveConfig::preferences`]).
//!
//! # Safety rules
//!
//! The live host never reads the process environment or the home folder by itself:
//! `main` passes them in [`LiveConfig`]. It never writes a kubeconfig, never runs an
//! exec plugin that was not approved, and keeps tokens, plugin arguments and
//! environment values out of logs, of the store and of the UI.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use std::path::Path;

use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::TableId;
use kd_api::{
    Code, Command, ConnectionCommand, ConnectionStatus, Generation, Params, UnixMillis, ViewCell,
};

use crate::cli::CliArgs;
use crate::contexts::ContextEntry;
use crate::host::{CommandSender, EventReceiver, HostCommand, HostError, HostPhase, HostStatus};
use crate::login_env::{EnvSource, LoginShellCommand, checked_env_source};
use crate::settings::{AppDirs, Platform, PreferencesWriter, Settings, SettingsError};

/// Time between two engine ticks, in milliseconds (one 60 Hz frame).
const DEFAULT_TICK_MS: u64 = 16;

/// Capacity of the bounded event channel.
const DEFAULT_EVENT_CAPACITY: usize = 1024;

/// Where the environment of exec plugins comes from.
#[derive(Clone, PartialEq, Eq)]
pub enum PluginEnv {
    /// Read the user's login shell in the background (macOS, Linux; see
    /// [`crate::login_env`]).
    LoginShell(LoginShellCommand),
    /// Use these variables as they are: the process environment read by `main`
    /// (Windows, or a binary that cannot answer `--print-env`), or a test environment.
    Fixed(Vec<(String, String)>),
}

impl fmt::Debug for PluginEnv {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginEnv::LoginShell(command) => formatter
                .debug_tuple("LoginShell")
                .field(&command.shell)
                .finish(),
            // The values may hold secrets: only their number is shown.
            PluginEnv::Fixed(variables) => formatter
                .debug_struct("Fixed")
                .field("variables", &variables.len())
                .finish(),
        }
    }
}

/// Timings and limits of the live path. The app uses the defaults; tests shorten the
/// watch timeouts so that a half-open watch is noticed in seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTuning {
    /// `timeoutSeconds` of each watch request (120).
    pub watch_timeout_seconds: u32,
    /// Client deadline margin after `timeoutSeconds` (15 s).
    pub deadline_margin: Duration,
    /// Try streaming lists (`sendInitialEvents`) before paginated lists.
    pub streaming_lists: bool,
    /// `limit` of each LIST page (500).
    pub page_size: u32,
    /// Slow retry of a refused watch, jittered between half of it and all of it (60 s:
    /// a retry every 30 to 60 s). A refused cluster-wide watch is tried again at this
    /// pace while its kind is watched namespace by namespace.
    pub refusal_retry: Duration,
    /// LIST requests at once (6).
    pub max_concurrent_lists: usize,
    /// Timeout of a non-interactive exec plugin (30 s).
    pub plugin_timeout: Duration,
    /// Timeout once the plugin shows a URL or a device code (5 min).
    pub interactive_timeout: Duration,
    /// Wait before an automatic new attempt after a network failure (30 s); a failure
    /// of the credentials waits for "Réessayer".
    pub reconnect_after: Duration,
    /// Time between two periodic readings of the overview (one light LIST each, 15 s;
    /// the first pass over every kind goes at most one second apart); `None` turns
    /// them off (see `kd_core::overview::probe`).
    pub overview_probe_every: Option<Duration>,
    /// Time between two readings of the CPU and memory used (30 s); `None` turns them off
    /// (see `kd_core::usage`).
    pub usage_every: Option<Duration>,
}

impl Default for LiveTuning {
    fn default() -> Self {
        LiveTuning {
            watch_timeout_seconds: 120,
            deadline_margin: Duration::from_secs(15),
            streaming_lists: true,
            page_size: 500,
            refusal_retry: Duration::from_secs(60),
            max_concurrent_lists: 6,
            plugin_timeout: Duration::from_secs(30),
            interactive_timeout: Duration::from_secs(300),
            reconnect_after: Duration::from_secs(30),
            overview_probe_every: Some(Duration::from_secs(15)),
            usage_every: Some(Duration::from_secs(30)),
        }
    }
}

/// How to start a [`LiveHost`]: everything comes from the caller (`main` reads the
/// flags, `KUBECONFIG`, the home folder and the environment; tests give fixtures).
#[derive(Debug, Clone)]
pub struct LiveConfig {
    /// The `--kubeconfig` flags (they replace `KUBECONFIG`; each must exist).
    pub kubeconfig_flags: Vec<PathBuf>,
    /// The raw `KUBECONFIG` value, if set.
    pub kubeconfig_env: Option<OsString>,
    /// The home folder, for `~/.kube/config` when neither flags nor `KUBECONFIG` are
    /// given. `None` never reads a default kubeconfig.
    pub home: Option<PathBuf>,
    /// The context to open: the `--context` flag, or the one the launch rule or a pick
    /// chose ([`crate::launch`]). `None` makes a [`LiveHost`] use the current context
    /// of the kubeconfig (`kd probe`, tests); the app always names the context.
    pub context: Option<String>,
    /// Kubeconfig files opened in the app for this run only, read after every other
    /// file with the remembered ones ([`LiveConfig::added_kubeconfig_files`]): the
    /// `--added-kubeconfig` files of a relaunch after a core panic, the paths
    /// `preferences.toml` cannot keep ([`crate::settings::can_remember`]), and every
    /// file opened without a preferences writer (`kd`, tests). With a writer, "Open a
    /// kubeconfig file…" remembers the file in the preferences instead
    /// ([`LiveConfig::add_kubeconfig_file`]).
    pub added_kubeconfigs: Vec<PathBuf>,
    /// Plugin folders added in the app for this run only ("Add folder…" without a
    /// preferences writer: `kd`, tests), searched after the remembered ones
    /// ([`LiveConfig::plugin_folders`]). With a writer, "Add folder…" remembers the
    /// folder in the preferences instead ([`LiveConfig::add_plugin_folder`]).
    pub added_plugin_folders: Vec<PathBuf>,
    /// The preferences of the app: the kubeconfig files and the plugin folders added
    /// in the app (remembered from one launch to the next), and the context opened
    /// last, which a live host records once its threads run, when its auth is
    /// supported (its presence ends the first launch: [`crate::launch`]).
    /// `None` records nothing and remembers no file (`kd`, tests).
    /// Share one writer with the UI (clones share their value).
    pub preferences: Option<PreferencesWriter>,
    /// The app folders: the store lives in `cache`, approvals and the installation key
    /// in `data`.
    pub dirs: AppDirs,
    /// The settings (extra kubeconfig files, extra PATH, namespace cap).
    pub settings: Settings,
    /// Namespaces watched one by one when a cluster-wide watch is refused, after the
    /// namespace of the context.
    pub fallback_namespaces: Vec<String>,
    /// The environment of exec plugins.
    pub env: PluginEnv,
    /// Capacity of the bounded event channel.
    pub event_capacity: usize,
    /// Time between two engine ticks, in milliseconds.
    pub tick_ms: u64,
    /// Timings and limits.
    pub tuning: LiveTuning,
    /// How exec opens a terminal (the launcher, the script folder, the platform).
    pub exec: crate::terminal::ExecConfig,
    /// Where the API key of the cluster assistant is kept: a
    /// [`crate::assistant::MemoryKeyStore`] by default; only the UI `main` puts the
    /// store of the system here ([`crate::app_key_store::AppKeyStore`]). Blocking: the live
    /// host reads it off its threads (`spawn_blocking`).
    pub key_store: Arc<dyn crate::assistant::ApiKeyStore>,
    /// Shows the notifications of the new problems ([`crate::issue_news`]); `None`: none
    /// (`kd`, tests, a system without support).
    pub notifier: Option<Arc<dyn crate::issue_news::IssueNotifier>>,
    /// Whether this session is the last opening of its context for the picker (rule P3): it
    /// then leaves a file in the `data` folder. `false` for `kd probe`, which is not the app.
    pub keep_last_opened: bool,
}

impl LiveConfig {
    /// A configuration with the default settings, tuning and channel sizes.
    pub fn new(dirs: AppDirs, env: PluginEnv) -> Self {
        LiveConfig {
            kubeconfig_flags: Vec::new(),
            kubeconfig_env: None,
            home: None,
            context: None,
            added_kubeconfigs: Vec::new(),
            added_plugin_folders: Vec::new(),
            preferences: None,
            dirs,
            settings: Settings::default(),
            fallback_namespaces: Vec::new(),
            env,
            event_capacity: DEFAULT_EVENT_CAPACITY,
            tick_ms: DEFAULT_TICK_MS,
            tuning: LiveTuning::default(),
            exec: crate::terminal::ExecConfig::default(),
            key_store: Arc::new(crate::assistant::MemoryKeyStore::default()),
            notifier: None,
            keep_last_opened: true,
        }
    }
}

impl LiveConfig {
    /// The configuration `main` builds for this user: the flags of `cli`, and
    /// `HOME`, `KUBECONFIG`, `SHELL`, the `XDG_*` folders and the binary path read
    /// from the process environment (the only place that reads it), the settings file
    /// of the app folders, and the login shell as the plugin environment (or the
    /// process environment when this binary cannot answer `--print-env`, see
    /// [`crate::login_env::checked_env_source`]).
    ///
    /// An app started from the Finder or the Dock has no `KUBECONFIG`: without
    /// `--kubeconfig`, and when stdin is not a terminal, `KUBECONFIG` is then read once
    /// from the login shell (at most [`crate::login_env::LOGIN_ENV_TIMEOUT`], about
    /// 0.4 s with a usual zsh), so the files of the shell rc are merged as in a
    /// terminal.
    ///
    /// The app folders are chosen first, after the folders of the old name moved
    /// ([`crate::migration::app_dirs_moved`]): before the settings are read, before any
    /// folder is created, before the logs start and before the instance lock is taken.
    ///
    /// `None` when `HOME` is not set (on Windows, nor `USERPROFILE`). The settings error, if
    /// any, comes second (the defaults are then used), and what the move did third: log it
    /// once the file logs run ([`crate::migration::Migration::log`]).
    pub fn from_process(
        cli: &CliArgs,
    ) -> Option<(
        LiveConfig,
        Option<SettingsError>,
        crate::migration::Migration,
    )> {
        let home = crate::settings::home_dir()?;
        let (dirs, migration) =
            crate::migration::app_dirs_moved(&home, |name| std::env::var(name).ok());
        let (settings, error) = crate::settings::load(&dirs.settings_file());
        let app = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("kubetaro"));
        let source = checked_env_source(
            Platform::current(),
            std::env::var_os("SHELL").as_deref(),
            std::env::var_os(crate::login_env::RESOLVING_ENV_VAR).as_deref(),
            &app,
        );
        let env = match source {
            EnvSource::LoginShell(command) => PluginEnv::LoginShell(command),
            EnvSource::ProcessEnv => PluginEnv::Fixed(
                std::env::vars_os()
                    .filter_map(|(name, value)| {
                        Some((name.into_string().ok()?, value.into_string().ok()?))
                    })
                    .collect(),
            ),
        };
        let mut kubeconfig_env = std::env::var_os("KUBECONFIG");
        // Started from the Finder or the Dock: the kubeconfig list of the shell rc.
        if let PluginEnv::LoginShell(command) = &env {
            use std::io::IsTerminal;
            let from_terminal = std::io::stdin().is_terminal();
            if crate::live_runtime::login_kubeconfig::wanted(
                !cli.kubeconfig.is_empty(),
                kubeconfig_env.is_some(),
                from_terminal,
            ) {
                kubeconfig_env = crate::live_runtime::login_kubeconfig::read(command);
            }
        }
        let mut config = LiveConfig::new(dirs, env);
        config.kubeconfig_flags = cli.kubeconfig.clone();
        config.kubeconfig_env = kubeconfig_env;
        config.home = Some(home);
        config.context = cli.context.clone();
        // A relaunch after a core panic: the files the previous process had opened in
        // the app (the remembered ones too: each is listed once).
        config.added_kubeconfigs = cli.added_kubeconfigs.clone();
        config.settings = settings;
        Some((config, error, migration))
    }

    /// The kubeconfig files opened in the app, in their order: the files remembered in
    /// the preferences ([`crate::settings::Preferences::kubeconfig_files`], read at
    /// each call, so an add or a forget shows at the next read), then
    /// [`LiveConfig::added_kubeconfigs`]; a path is listed once (its first place kept).
    /// They are read after every other kubeconfig file, never as a source of the
    /// `current-context`. Without preferences (`kd`) none is remembered.
    pub fn added_kubeconfig_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self
            .preferences
            .as_ref()
            .map(|preferences| preferences.current().kubeconfig_files)
            .unwrap_or_default();
        for file in &self.added_kubeconfigs {
            if !files.contains(file) {
                files.push(file.clone());
            }
        }
        files
    }

    /// The plugin folders added in the app ("Add folder…"), in their order: the folders
    /// remembered in the preferences ([`crate::settings::Preferences::plugin_folders`],
    /// read at each call), then [`LiveConfig::added_plugin_folders`]; each once. Without
    /// preferences (`kd`) none is remembered.
    pub fn plugin_folders(&self) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = self
            .preferences
            .as_ref()
            .map(|preferences| preferences.current().plugin_folders)
            .unwrap_or_default();
        for folder in &self.added_plugin_folders {
            if !folders.contains(folder) {
                folders.push(folder.clone());
            }
        }
        folders
    }

    /// The folders searched for exec plugins and kubectl after the `PATH` of the login
    /// shell, in order: the `extra_path` of the settings, then the plugin folders added
    /// in the app ([`LiveConfig::plugin_folders`]) that it does not list. Searched in
    /// this order, a folder added in the app never shadows a program found earlier. A
    /// live host takes it as its `extra_path` when it starts (a relaunch after a core
    /// panic reads the remembered folders again), and adds the folders of
    /// [`kd_api::ConnectionCommand::AddPluginFolder`] while it runs.
    pub fn plugin_extra_path(&self) -> Vec<PathBuf> {
        let mut folders = self.settings.extra_path.clone();
        for folder in self.plugin_folders() {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }

    /// "Add folder…" (on the banner of a plugin not found): searches `path` for exec
    /// plugins and kubectl too, after every other folder ([`LiveConfig::plugin_extra_path`]).
    /// In order:
    ///
    /// 1. it is refused (`auth.plugin_folder_invalid`) unless it is an existing folder
    ///    (a link to one is followed; the path is kept as given) whose path
    ///    `preferences.toml` can keep: absolute, UTF-8, no NUL byte, at most
    ///    [`crate::settings::MAX_SAVED_PATH_BYTES`] ([`crate::settings::can_remember`]),
    ///    and that a `PATH` can hold: no `PATH` separator, no line break;
    /// 2. a folder searched already (an `extra_path` entry of the settings, or a folder
    ///    added before) changes nothing;
    /// 3. one more than [`crate::settings::MAX_PLUGIN_FOLDERS`] is refused
    ///    (`auth.plugin_too_many_folders`);
    /// 4. accepted: with a preferences writer, it is remembered in `preferences.toml`
    ///    (written before this returns: the call runs off the UI thread); otherwise it
    ///    holds for this run only ([`LiveConfig::added_plugin_folders`]).
    ///
    /// A refusal writes nothing; its parameters give the path. Nothing runs here: a
    /// running host learns the folder from [`kd_api::ConnectionCommand::AddPluginFolder`]
    /// (the UI sends it), the next host started from this configuration reads it, and a
    /// plugin found there is a program never approved, so the approval dialog shows
    /// before it runs.
    pub fn add_plugin_folder(&mut self, path: &Path) -> Result<(), (Code, Params)> {
        let refusal = |code: Code| {
            let params = Params::from([(
                kd_api::codes::param::PATH.to_string(),
                path.display().to_string(),
            )]);
            (code, params)
        };
        if !crate::settings::can_remember(path) || !is_plugin_folder(path) {
            return Err(refusal(Code::AuthPluginFolderInvalid));
        }
        if self.plugin_extra_path().iter().any(|folder| folder == path) {
            return Ok(());
        }
        if self.plugin_folders().len() >= crate::settings::MAX_PLUGIN_FOLDERS {
            return Err(refusal(Code::AuthPluginTooManyFolders));
        }
        match &self.preferences {
            Some(writer) => {
                // Written before the host is told (the caller is off the UI thread).
                if let Some(thread) = writer.remember_plugin_folder(path) {
                    let _ = thread.join();
                }
            }
            None => self.added_plugin_folders.push(path.to_path_buf()),
        }
        Ok(())
    }

    /// "Open a kubeconfig file…": opens `path` in the app, after the other kubeconfig
    /// files, and reads the context list again (no network). In order:
    ///
    /// 1. the file is first read alone with the kubeconfig loader and its limits; it is
    ///    refused when it is missing (`auth.kubeconfig_not_found`), too big, unreadable,
    ///    not a regular file (never a FIFO, a socket, a device or a folder) or not a
    ///    kubeconfig (`auth.kubeconfig_invalid`), or holds no context
    ///    (`auth.kubeconfig_no_contexts`);
    /// 2. a file opened in the app already ([`LiveConfig::added_kubeconfig_files`],
    ///    compared as an absolute path) is not added twice: the list is read again;
    /// 3. a launch source (a `--kubeconfig` flag, an entry of `KUBECONFIG`, the
    ///    default file or an `extra_kubeconfigs` entry of the settings) and a file whose
    ///    every context is listed already (the first file of a name wins) are refused
    ///    (`auth.kubeconfig_no_new_contexts`: it would add no row);
    /// 4. one more than [`crate::settings::MAX_REMEMBERED_KUBECONFIGS`] is refused
    ///    (`auth.kubeconfig_too_many_files`);
    /// 5. accepted: with a preferences writer, its absolute path is remembered in
    ///    `preferences.toml` (written before this returns: the call runs off the UI
    ///    thread); otherwise, or for a path the file cannot keep, it holds for this run
    ///    only ([`LiveConfig::added_kubeconfigs`]).
    ///
    /// A refusal writes nothing and changes nothing; its parameters give the path (and a
    /// location in the file), never its text. The file is never written. The next host
    /// started from this configuration (a pick) reads it too, and gives it to exec
    /// plugins in `KUBECONFIG`; a context of it still needs a pick, and its exec plugin
    /// its approval. Nothing is sent to a cluster.
    pub fn add_kubeconfig_file(&mut self, path: &Path) -> Result<ContextList, (Code, Params)> {
        let names = crate::live_runtime::check_kubeconfig_file(path)?;
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let opened = self.added_kubeconfig_files();
        if opened.contains(&absolute) {
            return Ok(read_contexts(self));
        }
        let refusal = |code: Code| {
            let params = Params::from([(
                kd_api::codes::param::PATH.to_string(),
                path.display().to_string(),
            )]);
            (code, params)
        };
        if crate::live_runtime::launch_source_paths(self).contains(&absolute) {
            return Err(refusal(Code::AuthKubeconfigNoNewContexts));
        }
        crate::live_runtime::check_new_contexts(self, path, &names)?;
        if opened.len() >= crate::settings::MAX_REMEMBERED_KUBECONFIGS {
            return Err(refusal(Code::AuthKubeconfigTooManyFiles));
        }
        match &self.preferences {
            Some(writer) if crate::settings::can_remember(&absolute) => {
                // Written before the list shows it (the caller is off the UI thread).
                if let Some(thread) = writer.remember_kubeconfig_file(&absolute) {
                    let _ = thread.join();
                }
            }
            _ => self.added_kubeconfigs.push(absolute),
        }
        Ok(read_contexts(self))
    }

    /// "Forget" in the files box of the picker: `path` is no longer a kubeconfig file
    /// opened in the app (removed from [`LiveConfig::added_kubeconfigs`] and from the
    /// preferences, written before this returns), and the context list is read again:
    /// its contexts leave the list. **The file on disk is never touched.** Opening it
    /// again remembers it again, at the end of the list.
    ///
    /// The file that adds the context this configuration has open
    /// ([`LiveConfig::context`]) cannot be forgotten: the list comes back unchanged and
    /// nothing is written (the UI never asks). A path that is not opened in the app
    /// changes nothing. A forget never stops or changes a running host, and nothing is
    /// sent to a cluster.
    pub fn forget_kubeconfig_file(&mut self, path: &Path) -> ContextList {
        let list = read_contexts(self);
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let in_use = self.context.as_deref().is_some_and(|open| {
            list.added.iter().any(|file| {
                (file.path == path || file.path == absolute)
                    && matches!(&file.state, AddedState::Read { contexts } if contexts.iter().any(|name| name == open))
            })
        });
        let opened = self
            .added_kubeconfig_files()
            .iter()
            .any(|file| file == path || *file == absolute);
        if in_use || !opened {
            return list;
        }
        self.added_kubeconfigs
            .retain(|file| file != path && *file != absolute);
        if let Some(writer) = &self.preferences {
            for file in [path, absolute.as_path()] {
                if let Some(thread) = writer.forget_kubeconfig_file(file) {
                    let _ = thread.join();
                }
            }
        }
        read_contexts(self)
    }
}

/// Whether `path` may be searched for exec plugins: an absolute path of an existing
/// folder (a link to one is followed) that a `PATH` can hold, so neither the `PATH`
/// separator (`:` on Unix, which a Finder name with `/` becomes) nor a line break (the
/// scripts of exec and login refuse it). The host checks a folder of
/// [`kd_api::ConnectionCommand::AddPluginFolder`] again with it.
pub(crate) fn is_plugin_folder(path: &Path) -> bool {
    path.is_absolute()
        && path.is_dir()
        && std::env::join_paths([path]).is_ok()
        && !path.to_string_lossy().contains(['\n', '\r'])
}

/// A kubeconfig file opened in the app ("Open a kubeconfig file…"), as the context list
/// last read it ([`ContextList::added`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedKubeconfig {
    /// The path, as remembered (absolute).
    pub path: PathBuf,
    /// What became of it at that read.
    pub state: AddedState,
}

/// What became of a kubeconfig file opened in the app at a read of the context list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddedState {
    /// Read: the contexts it adds (names first defined in it), in its order; empty
    /// when it adds none (an empty file, `/dev/null`, every name already listed).
    Read {
        /// The context names.
        contexts: Vec<String>,
    },
    /// The same path is a launch source: read once, there.
    AlreadyRead,
    /// Not read: `auth.kubeconfig_not_found` (missing) or `auth.kubeconfig_invalid`
    /// (unreadable, too big, not a regular file, not a kubeconfig), with the path and
    /// a location, never the file's text.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (the path, a location).
        params: Params,
    },
    /// Not read: the list itself cannot be read ([`ContextList::error`]).
    NotRead,
}

/// The merged contexts of the kubeconfig files, read without any network access.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContextList {
    /// The files read, in merge order, each once: the launch sources, then the files
    /// opened in the app that were read.
    pub files: Vec<PathBuf>,
    /// The `current-context` of the kubeconfig, if any (from the launch sources only:
    /// never a file opened in the app).
    pub current: Option<String>,
    /// Every context, in kubeconfig order. `current` marks the context opened: for
    /// [`read_contexts`] the `context` of the configuration (none before a pick), for
    /// a [`LiveHost`] the context it uses. `kubeconfig_current` marks the
    /// kubeconfig's `current-context`, on a row of a launch source only (never on a row
    /// a file opened in the app adds).
    pub contexts: Vec<ContextEntry>,
    /// Why the list is empty or incomplete (`auth.kubeconfig_not_found`,
    /// `auth.kubeconfig_invalid`), for the empty screen.
    pub error: Option<(Code, Params)>,
    /// The kubeconfig files opened in the app ([`LiveConfig::added_kubeconfig_files`]),
    /// in their order, each with what became of it: one with a problem never blocks
    /// the list (the picker shows it with its problem).
    pub added: Vec<AddedKubeconfig>,
}

/// Reads the contexts of the kubeconfig of `config` (no network, nothing written): the
/// context picker and `kd contexts`.
pub fn read_contexts(config: &LiveConfig) -> ContextList {
    crate::live_runtime::read_contexts(config)
}

/// The `kubectl auth can-i list <resource> --all-namespaces [--context=<context>]`
/// command to copy for a cluster-wide reading the user may not do (an overview reading
/// refused with a 403): the values are quoted for a POSIX shell, and `None` when one
/// holds a control character. The app never runs it.
pub fn can_i_list_all_namespaces(resource: &str, context: Option<&str>) -> Option<String> {
    crate::live_runtime::can_i_list_all_namespaces(resource, context)
}

/// Kills the whole process group of every port-forward of this process; returns how
/// many there were. The UI calls it when its window closes (quit): a forward never
/// outlives the app, except when the app itself is killed (`SIGKILL`).
pub fn stop_all_port_forwards() -> usize {
    crate::port_forward::stop_all()
}

/// What the environment of exec plugins holds, for `kd print-env`: variable names and
/// `PATH` entries only, never a value of another variable.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginEnvSummary {
    /// How it was read: `zsh -il (0.4 s)`, `zsh -il (no answer in 3 s)`, `given`.
    pub source: String,
    /// The entries of `PATH`, in order (where exec plugins are looked for).
    pub path: Vec<String>,
    /// The names of every variable, sorted.
    pub names: Vec<String>,
}

/// Reads the environment exec plugins would get (runs the login shell, at most its
/// timeout) and describes it without its values.
pub fn describe_plugin_env(env: &PluginEnv) -> PluginEnvSummary {
    crate::live_runtime::describe_plugin_env(env)
}

/// The running live host. Dropping it stops both threads (the exec plugin that may run
/// is killed with its process group).
pub struct LiveHost {
    pub(crate) pods: ViewCell<PodRow>,
    pub(crate) external_secrets: ViewCell<ExternalSecretRow>,
    pub(crate) kinds: kd_api::resources::KindListCell,
    pub(crate) kind_view: kd_api::resources::KindViewCell,
    pub(crate) palette: crate::palette::PaletteCell,
    pub(crate) fleet: kd_api::fleet::FleetCell,
    pub(crate) usage: kd_api::usage::UsageCell,
    pub(crate) shells: crate::pod_shell::PodShells,
    pub(crate) files: crate::pod_files::PodFiles,
    pub(crate) releases: crate::release_changes::ReleaseChanges,
    pub(crate) events: EventReceiver,
    pub(crate) commands: CommandSender,
    pub(crate) contexts: Vec<ContextEntry>,
    pub(crate) status: Arc<Mutex<HostStatus>>,
    pub(crate) threads: Option<crate::live_runtime::Threads>,
    /// The installation key and the logs folder, for the diagnostic report.
    pub(crate) report: crate::diagnostic_report::ReportSource,
}

impl fmt::Debug for LiveHost {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LiveHost")
            .field("running", &self.threads.is_some())
            .field("status", &self.status())
            .finish()
    }
}

impl LiveHost {
    /// Starts the host without a waker: the UI polls once per frame.
    pub fn start(config: LiveConfig) -> Result<LiveHost, HostError> {
        crate::live_runtime::start(config, None, crate::live_runtime::Backend::Network)
    }

    /// Starts the host; the engine thread calls `waker` after each tick that has
    /// something new for the UI (the rules are in [`crate::host`]).
    pub fn start_with_waker(
        config: LiveConfig,
        waker: impl Fn() + Send + Sync + 'static,
    ) -> Result<LiveHost, HostError> {
        crate::live_runtime::start(
            config,
            Some(Arc::new(waker)),
            crate::live_runtime::Backend::Network,
        )
    }

    /// The published Pods view (a shared handle: clone it freely).
    pub fn pods(&self) -> ViewCell<PodRow> {
        self.pods.clone()
    }

    /// The published ExternalSecrets view.
    pub fn external_secrets(&self) -> ViewCell<ExternalSecretRow> {
        self.external_secrets.clone()
    }

    /// The kinds the cluster serves (discovery); the kinds of the six
    /// groups until discovery answers.
    pub fn kinds(&self) -> kd_api::resources::KindListCell {
        self.kinds.clone()
    }

    /// The generic table of the open kind (`Command::OpenKind`).
    pub fn kind_view(&self) -> kd_api::resources::KindViewCell {
        self.kind_view.clone()
    }

    /// The index of the command palette ([`crate::palette`]), built on the engine
    /// thread while the UI wants it.
    pub fn palette(&self) -> crate::palette::PaletteCell {
        self.palette.clone()
    }

    /// The Nodes and the Pods of the Overview, kept up to date while the UI wants them
    /// ([`kd_api::fleet::FleetCell::set_wanted`]).
    pub fn fleet(&self) -> kd_api::fleet::FleetCell {
        self.fleet.clone()
    }

    /// The CPU and memory that Pods and Nodes use, published at each reading.
    pub fn usage(&self) -> kd_api::usage::UsageCell {
        self.usage.clone()
    }

    /// The shells open in the panel of the app.
    pub fn shells(&self) -> crate::pod_shell::PodShells {
        self.shells.clone()
    }

    /// The files of the containers: the folder on screen, the copy that runs.
    pub fn files(&self) -> crate::pod_files::PodFiles {
        self.files.clone()
    }

    /// The changes of the Helm releases: the one being prepared, those that run.
    pub fn releases(&self) -> crate::release_changes::ReleaseChanges {
        self.releases.clone()
    }

    /// The event receiver (keep a single reader).
    pub fn events(&self) -> EventReceiver {
        self.events.clone()
    }

    /// A command sender.
    pub fn commands(&self) -> CommandSender {
        self.commands.clone()
    }

    /// The contexts of the kubeconfig, read at start; the one in use is `current`.
    pub fn contexts(&self) -> &[ContextEntry] {
        &self.contexts
    }

    /// A copy of the host status (with the connection status).
    pub fn status(&self) -> HostStatus {
        match self.status.lock() {
            Ok(status) => status.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// A copy of the connection status.
    pub fn connection(&self) -> ConnectionStatus {
        self.status().connection
    }

    /// The diagnostic report of this host ([`crate::diagnostic`]): pseudonyms with the
    /// installation key, the last panic report of the logs folder.
    pub fn diagnostic_report(&self, env: &crate::ReportEnv) -> String {
        self.report
            .report("live", &self.status(), &self.contexts, env, self.now())
    }

    /// The host clock: the system clock in milliseconds.
    pub fn now(&self) -> UnixMillis {
        crate::clock::system_now()
    }

    /// Sends a command (same as [`CommandSender::send`]).
    pub fn send(&self, generation: Generation, command: Command) -> Result<(), HostError> {
        self.commands.send(generation, command)
    }

    /// Answers the connection: approve or reject a plugin, cancel, retry. The command
    /// is tagged with the generation of the last Pods view.
    pub fn answer(&self, request: ConnectionCommand) -> Result<(), HostError> {
        let generation = crate::generation_of(&self.pods.load());
        self.send(generation, Command::Connection { request })
    }

    /// Waits until `condition` holds for the status, checking every 5 ms, at most
    /// `timeout`. For tests and `kd probe`; never on a UI thread.
    pub fn wait_for(
        &self,
        timeout: Duration,
        mut condition: impl FnMut(&HostStatus) -> bool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if condition(&self.status()) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whether the core stopped on its own: the engine or the I/O thread ended by a
    /// panic while the host runs (its report was written by the panic hook). The app
    /// then relaunches itself (`app_startup::relaunch_after_core_panic`). A panic inside
    /// one watch task does not stop a thread and is not counted yet.
    pub fn core_stopped(&self) -> bool {
        self.threads
            .as_ref()
            .is_some_and(crate::live_runtime::Threads::any_panicked)
    }

    /// Stops both threads and waits for them.
    pub fn shutdown(mut self) -> Result<(), HostError> {
        self.stop()
    }

    /// Stops both threads and waits for them (also done when the host is dropped):
    /// the exec plugin of the connection is killed with its process group.
    pub fn stop(&mut self) -> Result<(), HostError> {
        let Some(threads) = self.threads.take() else {
            return Ok(());
        };
        let _ = self.commands.control.send(HostCommand::Shutdown);
        threads.join()
    }
}

impl Drop for LiveHost {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// The app before a pick: the launch rule gave no context ([`crate::launch`]).
///
/// It holds the context list of the kubeconfig files, read from local files only
/// (with the cache times of "last opened", read from the cache folder), and **nothing
/// else happens**: no thread, no tokio runtime, no exec plugin, no HTTP or DNS request,
/// no store opened, no watch, nothing written (not even the app folders or the
/// installation key). It has no transport at all, so nothing can be sent: its views
/// are empty, it never has an event, every command is refused with
/// [`HostError::Stopped`] (nothing is queued), and its status is
/// [`HostPhase::NoContext`] with no context ([`ConnectionState::Offline`]). A pick
/// starts a [`LiveHost`] through [`crate::launch::pick`] on its configuration, exactly
/// like a launch with `--context NAME`.
///
/// [`ConnectionState::Offline`]: kd_api::connection::ConnectionState::Offline
pub struct NoContextHost {
    // Boxed: a `Host` stays the size of a live host.
    config: Box<LiveConfig>,
    list: Box<ContextList>,
    pods: ViewCell<PodRow>,
    external_secrets: ViewCell<ExternalSecretRow>,
    kinds: kd_api::resources::KindListCell,
    kind_view: kd_api::resources::KindViewCell,
    palette: crate::palette::PaletteCell,
    fleet: kd_api::fleet::FleetCell,
    usage: kd_api::usage::UsageCell,
    events: EventReceiver,
    commands: CommandSender,
    status: Box<HostStatus>,
}

impl fmt::Debug for NoContextHost {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NoContextHost")
            .field("contexts", &self.list.contexts.len())
            .finish()
    }
}

impl NoContextHost {
    /// Reads the context list of `config` ([`read_contexts`]: local files only,
    /// nothing written) and starts nothing. `config.context` is ignored.
    pub fn start(config: LiveConfig) -> NoContextHost {
        let config = LiveConfig {
            context: None,
            ..config
        };
        let list = read_contexts(&config);
        // A channel whose sender is gone: never an event.
        let (_, events) = crossbeam_channel::bounded(0);
        // A channel whose receiver is gone: every command is refused, none is queued.
        let (control, _) = crossbeam_channel::unbounded::<HostCommand>();
        let status = HostStatus {
            now: crate::clock::system_now(),
            phase: HostPhase::NoContext,
            ..HostStatus::default()
        };
        NoContextHost {
            config: Box::new(config),
            list: Box::new(list),
            pods: ViewCell::new(TableId::Pods),
            external_secrets: ViewCell::new(TableId::ExternalSecrets),
            kinds: kd_api::resources::KindListCell::default(),
            kind_view: kd_api::resources::KindViewCell::new(kd_api::resources::KindView::closed()),
            palette: crate::palette::PaletteCell::new(),
            fleet: kd_api::fleet::FleetCell::new(),
            usage: kd_api::usage::UsageCell::new(),
            events: EventReceiver { events },
            commands: CommandSender { control },
            status: Box::new(status),
        }
    }

    /// The configuration a pick starts from ([`crate::launch::pick`]); its `context`
    /// is `None`.
    pub fn config(&self) -> &LiveConfig {
        &self.config
    }

    /// The context list read at start: files, `current-context`, entries (none
    /// `current`), and the error of a kubeconfig that cannot be used.
    pub fn context_list(&self) -> &ContextList {
        &self.list
    }

    /// The contexts read at start; none is `current`.
    pub fn contexts(&self) -> &[ContextEntry] {
        &self.list.contexts
    }

    /// An empty Pods view.
    pub fn pods(&self) -> ViewCell<PodRow> {
        self.pods.clone()
    }

    /// An empty ExternalSecrets view.
    pub fn external_secrets(&self) -> ViewCell<ExternalSecretRow> {
        self.external_secrets.clone()
    }

    /// No kind: nothing was discovered.
    pub fn kinds(&self) -> kd_api::resources::KindListCell {
        self.kinds.clone()
    }

    /// A closed generic table.
    pub fn kind_view(&self) -> kd_api::resources::KindViewCell {
        self.kind_view.clone()
    }

    /// An empty palette index (nothing builds it).
    pub fn palette(&self) -> crate::palette::PaletteCell {
        self.palette.clone()
    }

    /// A snapshot nothing fills.
    pub fn fleet(&self) -> kd_api::fleet::FleetCell {
        self.fleet.clone()
    }

    /// A snapshot nothing fills.
    pub fn usage(&self) -> kd_api::usage::UsageCell {
        self.usage.clone()
    }

    /// A receiver that never has an event.
    pub fn events(&self) -> EventReceiver {
        self.events.clone()
    }

    /// A sender whose every command is refused ([`HostError::Stopped`]).
    pub fn commands(&self) -> CommandSender {
        self.commands.clone()
    }

    /// The status: [`HostPhase::NoContext`], no context, offline.
    pub fn status(&self) -> HostStatus {
        HostStatus {
            now: self.now(),
            ..(*self.status).clone()
        }
    }

    /// The diagnostic report: the installation key if it exists (never created here)
    /// and the panic reports of the logs folder, no context.
    pub fn diagnostic_report(&self, env: &crate::ReportEnv) -> String {
        crate::diagnostic_report::no_context(&self.config, &self.status(), self.contexts(), env)
    }

    /// The system clock in milliseconds.
    pub fn now(&self) -> UnixMillis {
        crate::clock::system_now()
    }

    /// Refuses every command ([`HostError::Stopped`]): nothing is sent before a pick.
    pub fn send(&self, generation: Generation, command: Command) -> Result<(), HostError> {
        self.commands.send(generation, command)
    }
}

/// Which host to start: what the launch rule chose ([`crate::launch::plan`]).
#[derive(Debug, Clone)]
pub enum HostChoice {
    /// The live host (a real context).
    Live(Box<LiveConfig>),
    /// No context yet: the picker at launch ([`NoContextHost`], [`crate::launch`]).
    NoContext(Box<LiveConfig>),
}

/// Either host behind the same methods, so that a UI holds one type ([`HostChoice`]).
#[derive(Debug)]
pub enum Host {
    /// The live host.
    Live(LiveHost),
    /// No context open yet: the context list only, nothing runs.
    NoContext(NoContextHost),
}

impl Host {
    /// The diagnostic report of the host ([`crate::diagnostic`]), to show before it is
    /// copied. Holds no name: the context and an unknown exec plugin are pseudonyms.
    pub fn diagnostic_report(&self, env: &crate::ReportEnv) -> String {
        match self {
            Host::Live(host) => host.diagnostic_report(env),
            Host::NoContext(host) => host.diagnostic_report(env),
        }
    }

    /// Starts the chosen host; `waker` as in [`LiveHost::start_with_waker`]. The
    /// no-context start never calls it: nothing ever happens there.
    pub fn start_with_waker(
        choice: HostChoice,
        waker: impl Fn() + Send + Sync + 'static,
    ) -> Result<Host, HostError> {
        match choice {
            HostChoice::Live(config) => LiveHost::start_with_waker(*config, waker).map(Host::Live),
            HostChoice::NoContext(config) => Ok(Host::NoContext(NoContextHost::start(*config))),
        }
    }

    /// Starts the chosen host without a waker.
    pub fn start(choice: HostChoice) -> Result<Host, HostError> {
        match choice {
            HostChoice::Live(config) => LiveHost::start(*config).map(Host::Live),
            HostChoice::NoContext(config) => Ok(Host::NoContext(NoContextHost::start(*config))),
        }
    }

    /// The published Pods view.
    pub fn pods(&self) -> ViewCell<PodRow> {
        match self {
            Host::Live(host) => host.pods(),
            Host::NoContext(host) => host.pods(),
        }
    }

    /// The published ExternalSecrets view.
    pub fn external_secrets(&self) -> ViewCell<ExternalSecretRow> {
        match self {
            Host::Live(host) => host.external_secrets(),
            Host::NoContext(host) => host.external_secrets(),
        }
    }

    /// The kinds of the generic browser.
    pub fn kinds(&self) -> kd_api::resources::KindListCell {
        match self {
            Host::Live(host) => host.kinds(),
            Host::NoContext(host) => host.kinds(),
        }
    }

    /// The generic table of the open kind.
    pub fn kind_view(&self) -> kd_api::resources::KindViewCell {
        match self {
            Host::Live(host) => host.kind_view(),
            Host::NoContext(host) => host.kind_view(),
        }
    }

    /// The index of the command palette ([`crate::palette`]).
    pub fn palette(&self) -> crate::palette::PaletteCell {
        match self {
            Host::Live(host) => host.palette(),
            Host::NoContext(host) => host.palette(),
        }
    }

    /// The Nodes and the Pods of the Overview.
    pub fn fleet(&self) -> kd_api::fleet::FleetCell {
        match self {
            Host::Live(host) => host.fleet(),
            Host::NoContext(host) => host.fleet(),
        }
    }

    /// The CPU and memory that Pods and Nodes use.
    pub fn usage(&self) -> kd_api::usage::UsageCell {
        match self {
            Host::Live(host) => host.usage(),
            Host::NoContext(host) => host.usage(),
        }
    }

    /// The shells open in the panel of the app (none before the first pick).
    pub fn shells(&self) -> crate::pod_shell::PodShells {
        match self {
            Host::Live(host) => host.shells(),
            Host::NoContext(_) => crate::pod_shell::PodShells::default(),
        }
    }

    /// The files of the containers (none before the first pick).
    pub fn files(&self) -> crate::pod_files::PodFiles {
        match self {
            Host::Live(host) => host.files(),
            Host::NoContext(_) => crate::pod_files::PodFiles::default(),
        }
    }

    /// The changes of the Helm releases (none before the first pick).
    pub fn releases(&self) -> crate::release_changes::ReleaseChanges {
        match self {
            Host::Live(host) => host.releases(),
            Host::NoContext(_) => crate::release_changes::ReleaseChanges::default(),
        }
    }

    /// The event receiver (keep a single reader).
    pub fn events(&self) -> EventReceiver {
        match self {
            Host::Live(host) => host.events(),
            Host::NoContext(host) => host.events(),
        }
    }

    /// A command sender.
    pub fn commands(&self) -> CommandSender {
        match self {
            Host::Live(host) => host.commands(),
            Host::NoContext(host) => host.commands(),
        }
    }

    /// The contexts of the context picker, the one in use marked `current` (none for
    /// the no-context start).
    pub fn contexts(&self) -> &[ContextEntry] {
        match self {
            Host::Live(host) => host.contexts(),
            Host::NoContext(host) => host.contexts(),
        }
    }

    /// A copy of the host status.
    pub fn status(&self) -> HostStatus {
        match self {
            Host::Live(host) => host.status(),
            Host::NoContext(host) => host.status(),
        }
    }

    /// Stops the live host before the process ends without its destructors (the
    /// relaunch after a core panic); the no-context start runs nothing.
    pub fn stop(&mut self) -> Result<(), HostError> {
        match self {
            Host::NoContext(_) => Ok(()),
            Host::Live(host) => host.stop(),
        }
    }

    /// Whether the core of the live host stopped on its own
    /// ([`LiveHost::core_stopped`]); always `false` before a pick, where nothing runs.
    pub fn core_stopped(&self) -> bool {
        match self {
            Host::NoContext(_) => false,
            Host::Live(host) => host.core_stopped(),
        }
    }

    /// The host clock.
    pub fn now(&self) -> UnixMillis {
        match self {
            Host::Live(host) => host.now(),
            Host::NoContext(host) => host.now(),
        }
    }

    /// Sends a command.
    pub fn send(&self, generation: Generation, command: Command) -> Result<(), HostError> {
        self.commands().send(generation, command)
    }

    /// Waits until `condition` holds for the status, at most `timeout` (tests; never on
    /// a UI thread).
    pub fn wait_for(
        &self,
        timeout: Duration,
        mut condition: impl FnMut(&HostStatus) -> bool,
    ) -> bool {
        match self {
            Host::Live(host) => host.wait_for(timeout, condition),
            // Nothing changes there: one look is enough.
            Host::NoContext(host) => condition(&host.status()),
        }
    }

    /// Stops the host and waits for its threads.
    pub fn shutdown(self) -> Result<(), HostError> {
        match self {
            Host::Live(host) => host.shutdown(),
            Host::NoContext(_) => Ok(()),
        }
    }
}

/// A handle that joins a thread, for [`crate::live_runtime::Threads`].
pub(crate) type Joinable = JoinHandle<()>;
