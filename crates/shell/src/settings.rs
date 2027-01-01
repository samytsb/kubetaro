//! Settings and app folders.
//!
//! # `settings.toml`
//!
//! A hand-editable TOML file in [`AppDirs::config`] ([`AppDirs::settings_file`]).
//! Every key is optional and unknown keys are ignored:
//!
//! ```toml
//! # Shell of "exec": "sh" (default), "bash", or a `kubectl debug` template.
//! exec_shell = "bash"
//! # exec_shell = { kubectl_debug = "kubectl debug -it {pod} --image=busybox" }
//!
//! # Terminal command; {script} is replaced by the path of the script to run.
//! terminal_command = "open -a iTerm {script}"
//!
//! # Extra PATH folders for exec plugins (absolute paths).
//! extra_path = ["/opt/homebrew/bin"]
//!
//! # Most namespaces watched at once, 50 by default.
//! namespace_cap = 80
//!
//! # Extra kubeconfig files or folders (absolute paths).
//! extra_kubeconfigs = ["/Users/me/kubeconfigs"]
//! ```
//!
//! A missing file gives the defaults. A file that cannot be read or holds an invalid
//! value gives the defaults plus `generic.settings_invalid`; the error names the file
//! (and the log the line), never its text. The app never writes a kubeconfig, and never
//! writes this file except from the settings screen (v0.2).
//!
//! # Plugin approvals
//!
//! The approved exec plugins (one approval per fingerprint of command, arguments,
//! environment and kubeconfig path) are a list the app writes, so they live in their own
//! file in the data folder ([`AppDirs::approvals_file`]), read with [`load_approvals`]
//! and written with [`save_approvals`]. A fingerprint is a SHA-256 hex digest: it
//! reveals no argument or environment value.
//!
//! # `preferences.toml`
//!
//! What the user picks in the app itself is also written by the app, so it lives in its
//! own file next to `settings.toml` ([`AppDirs::preferences_file`]), read with
//! [`load_preferences`] and written with [`save_preferences`] (through a
//! [`PreferencesWriter`], off the UI thread):
//!
//! ```toml
//! # UI language: "en" (default), "fr", "es", "de" or "pt".
//! language = "fr"
//! # The context opened last in the app. While there is none, a launch without
//! # --context shows the picker (first launch); then it opens the current-context.
//! last_context = "prod-eu-west"
//! # Files opened with "Open a kubeconfig file…", read after the others at each launch.
//! kubeconfig_files = ["/Users/me/work/kwok-lab.yaml", "/Users/me/Downloads/old-staging.yaml"]
//! # Folders added with "Add folder…" (a plugin not found), searched for exec plugins.
//! plugin_folders = ["/Users/me/tools/bin"]
//! # The mode: "day" (light) or "night" (dark); without it, the one of the system.
//! light = "night"
//! # The sidebar: "folded" or "open".
//! sidebar = "folded"
//! # A notification for each new problem while the window is not in front.
//! notifications = true
//! # The image of the debug containers, when it is not busybox:1.36.
//! debug_image = "nicolaka/netshoot:v0.13"
//! # What the page "Compare" does not show.
//! compare_hidden = ["replicas", "resources"]
//! # The contexts of the page "All my clusters".
//! clusters = ["prod-eu-west", "staging"]
//!
//! # The newer versions of Kubetaro: the switch, the last request, what it said.
//! [new_version]
//! on = true
//! checked = "2026-12-24T19:39:00Z"
//! latest = "0.5.0"
//! dismissed = "0.5.0"
//!
//! # The cluster assistant (the API key is never here).
//! [assistant]
//! base_url = "https://llm.example.internal/v1"
//! model = "deepseek-chat"
//! key_saved = true
//!
//! # The namespaces picked for every list, per context.
//! [namespaces]
//! "prod-eu-west" = ["payments", "web"]
//!
//! # The Prometheus the charts of the CPU and memory go back in time with, per context.
//! [prometheus]
//! "prod-eu-west" = "monitoring/prometheus-operated:9090"
//! ```
//!
//! - `language`: the language of the sidebar foot menu.
//! - `last_context`: written when a live host starts on a context whose auth is
//!   supported (a pick in the picker, `--context`, or the launch rule itself), before
//!   its start returns. Its presence ends the first launch: from then on a launch
//!   without `--context` opens the kubeconfig's `current-context` ([`crate::launch`]).
//! - `kubeconfig_files`: the kubeconfig files opened in the app with "Open a kubeconfig
//!   file…", each as the absolute path picked (no link resolved), oldest first, at most
//!   [`MAX_REMEMBERED_KUBECONFIGS`]. They are read after the other kubeconfig files at
//!   each launch, never as a source of the `current-context` (the launch rule reads the
//!   other files only, [`crate::launch`]); "Forget" in the picker removes one (the file
//!   on disk is never touched). Adding or forgetting a file never ends the first
//!   launch. A path the file cannot keep ([`can_remember`]) holds for the run only.
//! - `plugin_folders`: the folders added with "Add folder…" on the banner of a plugin
//!   not found, each as the absolute path picked (no link resolved), oldest first, at
//!   most [`MAX_PLUGIN_FOLDERS`]. Each launch searches them for exec plugins and kubectl
//!   after the `PATH` of the login shell and the `extra_path` of `settings.toml`, so a
//!   program found earlier is never shadowed
//!   ([`crate::live::LiveConfig::plugin_extra_path`]). A plugin found there still needs
//!   its approval. The app has no button to remove one in v0.1: delete its entry here by
//!   hand, while the app is closed (an open window keeps searching it, and counts it
//!   toward the cap, until it quits).
//! - `light`: the mode the user chose, `day` (light) or `night` (dark). Absent: the one of
//!   the system. An app of before wrote an hour, `light_minutes` (0 to 1439): without
//!   `light` it is read as the light of that hour, and it is never written again.
//! - `sidebar`: whether the sidebar is folded to its rail. Absent: by the width of the
//!   window.
//! - `notifications`: `true` once the user turned them on in the "⋯" menu; left out
//!   otherwise.
//! - `debug_image`: the image the last debug shell started with
//!   ([`kd_api::debug_shell`]); left out when it is the usual one. A value that is not the
//!   name of an image is ignored.
//! - `compare_hidden`: the groups of differences the user hid on the page "Compare", by the
//!   names of [`CompareGroup::id`]; left out when none is. A name the app does not know is
//!   ignored.
//! - `clusters`: the contexts the user put on the page "All my clusters", by name, in the
//!   order of the kubeconfig; left out when there is none. Their names only: what the page
//!   reads of them is never written ([`crate::clusters`]).
//! - `[new_version]`: whether the app asks GitHub for its latest version, when it last did
//!   (kept while the switch is off: a day holds one request at most), the version it named
//!   and the one the user dismissed ([`crate::new_version`]); left out until the switch is
//!   turned on once.
//! - `[assistant]`: the base URL and the model of the cluster assistant, and whether a
//!   key was saved in the key store ([`crate::assistant`]); left out when all three are
//!   empty. Each key is read on its own; the URL and the model are checked again each
//!   time they are used. The API key itself is never in this file.
//! - `[namespaces]`: the namespaces picked for every list (the namespace token), per
//!   context name, sorted. A context with every namespace has no entry. The app
//!   restores them when it opens the context again ([`PreferencesWriter::set_namespaces`]
//!   writes them at each pick), and drops quietly a namespace the cluster no longer
//!   lists. At most [`MAX_SAVED_NAMESPACE_CONTEXTS`] contexts and
//!   [`MAX_SAVED_NAMESPACES`] namespaces per context; a context name longer than
//!   [`MAX_SAVED_NAME_BYTES`] holds for the run only. An entry that is not a namespace
//!   name is skipped.
//! - `[prometheus]`: the Service that answers like a Prometheus, per context where the user
//!   picked one in "Prometheus history…" ([`PreferencesWriter::set_prometheus`]). A context
//!   without an entry asks none. The same limits as `[namespaces]`.
//!
//! Reading it never fails, and each key is read on its own: a missing file gives the
//! defaults; a file that cannot be read or is not valid TOML gives the defaults; a
//! value of the wrong type or out of its range is ignored (the other keys are
//! kept); each entry of `kubeconfig_files` and of `plugin_folders` is read on
//! its own (one that is not a string, is empty, is not absolute, holds a NUL byte, is
//! too long or repeats an earlier one is skipped, and so is every entry after the
//! [`MAX_REMEMBERED_KUBECONFIGS`]th, or the [`MAX_PLUGIN_FOLDERS`]th; whether the file or
//! the folder exists is not checked here). Each case logs a warning that names the file,
//! never its text nor a context name or a path (never an error on screen: the user
//! only loses a choice made in the app, and picks it again). Unknown keys are ignored:
//! the `[environments]` table of older versions (context labels, removed) is read as
//! nothing and left out of the next write.
//! Writing serializes with the `toml` crate: a context name or a path is always a TOML
//! string, whatever it holds (quotes, newlines, `]`, `=`, unicode), and can never add
//! or change another key.

mod prometheus;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kd_api::compare::CompareGroup;
use kd_api::debug_shell::{DEFAULT_IMAGE, is_image_name};
use kd_api::{Code, Params, codes::param};
use kd_catalog::Locale;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::assistant::AssistantPrefs;
use crate::new_version::{NewVersionPrefs, WrittenNewVersion};

/// Name of the app folders. The folders of the old name move to it at startup
/// ([`crate::migration`]).
pub const APP_DIR_NAME: &str = "kubetaro";

/// Default namespace cap.
pub const DEFAULT_NAMESPACE_CAP: u32 = 50;

/// Name of the settings file in [`AppDirs::config`].
pub const SETTINGS_FILE_NAME: &str = "settings.toml";

/// Name of the plugin approvals file in [`AppDirs::data`].
pub const APPROVALS_FILE_NAME: &str = "exec-approvals.toml";

/// Name of the preferences file (written by the app) in [`AppDirs::config`].
pub const PREFERENCES_FILE_NAME: &str = "preferences.toml";

/// Name of the instance lock in [`AppDirs::data`].
pub const LOCK_FILE_NAME: &str = "instance.lock";

/// Name of the installation key (HMAC of the partition keys and the report) in
/// [`AppDirs::data`].
pub const INSTALL_KEY_FILE_NAME: &str = "install.key";

/// The `{script}` placeholder of [`Settings::terminal_command`].
pub const SCRIPT_PLACEHOLDER: &str = "{script}";

/// Largest settings or approvals file read (1 MiB); a larger one is invalid.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// The name of the download folder of a Linux user, in the environment and in `user-dirs.dirs`.
const DOWNLOAD_DIR: &str = "XDG_DOWNLOAD_DIR";

/// The platform whose folder conventions apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    /// `~/Library/...`.
    MacOs,
    /// The XDG base directories (Linux and the other Unix systems).
    Linux,
    /// `%APPDATA%` and `%LOCALAPPDATA%`.
    Windows,
}

impl Platform {
    /// The platform this build runs on.
    pub fn current() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }
}

/// The home folder of the user, from the process environment: `HOME`, else `USERPROFILE` on
/// Windows, which sets no `HOME`.
pub(crate) fn home_dir() -> Option<PathBuf> {
    home_dir_for(Platform::current(), |name| std::env::var_os(name))
}

fn home_dir_for(platform: Platform, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let names: &[&str] = match platform {
        Platform::MacOs | Platform::Linux => &["HOME"],
        Platform::Windows => &["HOME", "USERPROFILE"],
    };
    names
        .iter()
        .filter_map(|name| env(name))
        .find(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// The folder the user downloads to, from the process environment; `None` when there is none.
/// On Linux it is the one of `XDG_DOWNLOAD_DIR`, then of `user-dirs.dirs`, whose names are
/// often in the language of the user; else, as elsewhere, `~/Downloads`.
pub fn downloads_dir() -> Option<PathBuf> {
    downloads_dir_for(Platform::current(), |name| std::env::var_os(name))
}

fn downloads_dir_for(
    platform: Platform,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    let home = home_dir_for(platform, &env)?;
    let mut places = Vec::new();
    if platform == Platform::Linux {
        places.extend(env(DOWNLOAD_DIR).map(PathBuf::from));
        let config = env("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let named = std::fs::read_to_string(config.join("user-dirs.dirs"))
            .ok()
            .and_then(|text| named_download_dir(&text, &home));
        places.extend(named);
    }
    places.push(home.join("Downloads"));
    // A user without such a folder has the home folder named there.
    places
        .into_iter()
        .find(|folder| folder.is_absolute() && *folder != home && folder.is_dir())
}

/// The download folder a `user-dirs.dirs` names: `XDG_DOWNLOAD_DIR="$HOME/…"`, or an absolute
/// path, its special characters after a backslash.
fn named_download_dir(text: &str, home: &Path) -> Option<PathBuf> {
    let value = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix(DOWNLOAD_DIR)?.strip_prefix('='))
        .next_back()?;
    let value = value.strip_prefix('"')?;
    let (base, rest) = match value.strip_prefix("$HOME") {
        Some(rest) => (home, rest.strip_prefix('/').unwrap_or(rest)),
        None => (Path::new("/"), value.strip_prefix('/')?),
    };
    let mut path = String::new();
    let mut characters = rest.chars();
    loop {
        match characters.next()? {
            '"' => return Some(base.join(path)),
            '\\' => path.push(characters.next()?),
            character => path.push(character),
        }
    }
}

/// The app folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDirs {
    /// Settings: `~/Library/Application Support/<app>/` or `$XDG_CONFIG_HOME/<app>/`.
    pub config: PathBuf,
    /// Data (installation key 0600, exec approvals, instance lock):
    /// `~/Library/Application Support/<app>/` or `$XDG_DATA_HOME/<app>/`.
    pub data: PathBuf,
    /// Store, excluded from backups: `~/Library/Caches/<app>/` or `$XDG_CACHE_HOME/<app>/`.
    pub cache: PathBuf,
    /// Logs: `~/Library/Logs/<app>/` or `$XDG_STATE_HOME/<app>/logs/`.
    pub logs: PathBuf,
}

impl AppDirs {
    /// The settings file.
    pub fn settings_file(&self) -> PathBuf {
        self.config.join(SETTINGS_FILE_NAME)
    }

    /// The plugin approvals file.
    pub fn approvals_file(&self) -> PathBuf {
        self.data.join(APPROVALS_FILE_NAME)
    }

    /// The preferences file (written by the app, next to `settings.toml`).
    pub fn preferences_file(&self) -> PathBuf {
        self.config.join(PREFERENCES_FILE_NAME)
    }

    /// The instance lock.
    pub fn lock_file(&self) -> PathBuf {
        self.data.join(LOCK_FILE_NAME)
    }

    /// The installation key.
    pub fn install_key_file(&self) -> PathBuf {
        self.data.join(INSTALL_KEY_FILE_NAME)
    }

    /// Creates the four folders (mode 0700 on Unix when created here) and marks the
    /// cache with a `CACHEDIR.TAG`, which backup tools (borg, restic, tar
    /// `--exclude-caches`) skip; Time Machine already skips `~/Library/Caches`.
    pub fn create_all(&self) -> io::Result<()> {
        for folder in [&self.config, &self.data, &self.cache, &self.logs] {
            create_private_dir(folder)?;
        }
        let tag = self.cache.join("CACHEDIR.TAG");
        if !tag.exists() {
            std::fs::write(
                &tag,
                "Signature: 8a477f597d28d172789f06886806bc55\n\
                 # This folder is the local cache of Kubetaro; it can be deleted.\n",
            )?;
        }
        Ok(())
    }
}

/// The folders for `home` on this platform, reading the `XDG_*`, `APPDATA` and
/// `LOCALAPPDATA` variables through `env` (never the process environment directly, so
/// tests give a temp home). The app and `kd` get them from
/// [`crate::migration::app_dirs_moved`], which first moves the folders of the old name.
pub fn app_dirs(home: &Path, env: impl Fn(&str) -> Option<String>) -> AppDirs {
    app_dirs_for(Platform::current(), home, env)
}

/// The folders for `home` on `platform`. A variable is used only when it is a
/// non-empty absolute path (XDG base directory rule).
pub fn app_dirs_for(
    platform: Platform,
    home: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> AppDirs {
    app_dirs_named(APP_DIR_NAME, platform, home, env)
}

/// [`app_dirs_for`] with the folder name `name` (also used for the old name,
/// [`crate::migration`]).
pub(crate) fn app_dirs_named(
    name: &str,
    platform: Platform,
    home: &Path,
    env: impl Fn(&str) -> Option<String>,
) -> AppDirs {
    let base = |variable: &str, fallback: &[&str]| -> PathBuf {
        match env(variable).map(PathBuf::from) {
            Some(path) if path.is_absolute() => path,
            _ => fallback
                .iter()
                .fold(home.to_path_buf(), |path, part| path.join(part)),
        }
    };
    match platform {
        Platform::MacOs => {
            let library = home.join("Library");
            let support = library.join("Application Support").join(name);
            AppDirs {
                config: support.clone(),
                data: support,
                cache: library.join("Caches").join(name),
                logs: library.join("Logs").join(name),
            }
        }
        Platform::Linux => AppDirs {
            config: base("XDG_CONFIG_HOME", &[".config"]).join(name),
            data: base("XDG_DATA_HOME", &[".local", "share"]).join(name),
            cache: base("XDG_CACHE_HOME", &[".cache"]).join(name),
            logs: base("XDG_STATE_HOME", &[".local", "state"])
                .join(name)
                .join("logs"),
        },
        Platform::Windows => {
            let roaming = base("APPDATA", &["AppData", "Roaming"]).join(name);
            let local = base("LOCALAPPDATA", &["AppData", "Local"]).join(name);
            AppDirs {
                config: roaming.clone(),
                data: roaming,
                cache: local.join("cache"),
                logs: local.join("logs"),
            }
        }
    }
}

/// Creates `folder` and its parents; the folders created here get mode 0700 on Unix.
pub(crate) fn create_private_dir(folder: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder)
}

/// The shell used by "exec" (v0.1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ExecShell {
    /// `sh` (default).
    #[default]
    Sh,
    /// `bash`.
    Bash,
    /// A `kubectl debug` template.
    KubectlDebug(String),
}

/// The v0.1 settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Shell of "exec".
    pub exec_shell: ExecShell,
    /// Terminal command template with `{script}`.
    pub terminal_command: Option<String>,
    /// Extra PATH folders for exec plugins.
    pub extra_path: Vec<PathBuf>,
    /// Namespace cap ([`DEFAULT_NAMESPACE_CAP`]).
    pub namespace_cap: u32,
    /// Extra kubeconfig files or folders.
    pub extra_kubeconfigs: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            exec_shell: ExecShell::Sh,
            terminal_command: None,
            extra_path: Vec::new(),
            namespace_cap: DEFAULT_NAMESPACE_CAP,
            extra_kubeconfigs: Vec::new(),
        }
    }
}

/// The settings or approvals file cannot be read or parsed
/// (`generic.settings_invalid`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("settings file {path} is invalid")]
pub struct SettingsError {
    /// The file.
    pub path: PathBuf,
}

impl SettingsError {
    /// The code the UI renders.
    pub fn code(&self) -> Code {
        Code::GenericSettingsInvalid
    }

    /// The parameters of the code.
    pub fn params(&self) -> Params {
        Params::from([(param::PATH.to_string(), self.path.display().to_string())])
    }
}

/// `settings.toml` as written by hand. Every key is optional; unknown keys are ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawSettings {
    exec_shell: Option<RawExecShell>,
    terminal_command: Option<String>,
    extra_path: Vec<PathBuf>,
    namespace_cap: Option<u32>,
    extra_kubeconfigs: Vec<PathBuf>,
}

/// `exec_shell = "sh"`, `"bash"` or `{ kubectl_debug = "..." }`.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawExecShell {
    Name(String),
    KubectlDebug { kubectl_debug: String },
}

/// Why a settings value is refused (logged by name, never with the file text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Invalid {
    ExecShell,
    TerminalCommand,
    NamespaceCap,
    RelativePath,
}

impl RawSettings {
    /// The checked settings.
    fn into_settings(self) -> Result<Settings, Invalid> {
        let exec_shell = match self.exec_shell {
            None => ExecShell::Sh,
            Some(RawExecShell::Name(name)) => match name.as_str() {
                "sh" => ExecShell::Sh,
                "bash" => ExecShell::Bash,
                _ => return Err(Invalid::ExecShell),
            },
            Some(RawExecShell::KubectlDebug { kubectl_debug }) => {
                if kubectl_debug.trim().is_empty() {
                    return Err(Invalid::ExecShell);
                }
                ExecShell::KubectlDebug(kubectl_debug)
            }
        };
        if let Some(command) = &self.terminal_command
            && !command.contains(SCRIPT_PLACEHOLDER)
        {
            return Err(Invalid::TerminalCommand);
        }
        let namespace_cap = self.namespace_cap.unwrap_or(DEFAULT_NAMESPACE_CAP);
        if namespace_cap == 0 {
            return Err(Invalid::NamespaceCap);
        }
        let all_absolute = self
            .extra_path
            .iter()
            .chain(&self.extra_kubeconfigs)
            .all(|path| path.is_absolute());
        if !all_absolute {
            return Err(Invalid::RelativePath);
        }
        Ok(Settings {
            exec_shell,
            terminal_command: self.terminal_command,
            extra_path: self.extra_path,
            namespace_cap,
            extra_kubeconfigs: self.extra_kubeconfigs,
        })
    }
}

/// Reads the settings at `path`: a missing file gives the defaults without error; an
/// invalid one gives the defaults and the error.
pub fn load(path: &Path) -> (Settings, Option<SettingsError>) {
    let invalid = || SettingsError {
        path: path.to_path_buf(),
    };
    let text = match read_small_file(path) {
        Ok(None) => return (Settings::default(), None),
        Ok(Some(text)) => text,
        Err(()) => return (Settings::default(), Some(invalid())),
    };
    let raw: RawSettings = match toml::from_str(&text) {
        Ok(raw) => raw,
        Err(error) => {
            // The toml error quotes the file text: only its line is logged.
            let line = error.span().map(|span| line_of(&text, span.start));
            tracing::warn!(path = %path.display(), ?line, "settings file is not valid TOML");
            return (Settings::default(), Some(invalid()));
        }
    };
    match raw.into_settings() {
        Ok(settings) => (settings, None),
        Err(reason) => {
            tracing::warn!(path = %path.display(), ?reason, "settings value refused");
            (Settings::default(), Some(invalid()))
        }
    }
}

/// The approved exec plugins: their fingerprints (64 lowercase hex characters).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginApprovals {
    fingerprints: BTreeSet<String>,
}

impl PluginApprovals {
    /// No approval.
    pub fn new() -> Self {
        PluginApprovals::default()
    }

    /// Whether `fingerprint` is approved.
    pub fn contains(&self, fingerprint: &str) -> bool {
        self.fingerprints.contains(fingerprint)
    }

    /// Approves `fingerprint`; false when it is not a SHA-256 hex digest (then nothing
    /// is added) or was already approved.
    pub fn insert(&mut self, fingerprint: &str) -> bool {
        is_fingerprint(fingerprint) && self.fingerprints.insert(fingerprint.to_string())
    }

    /// Withdraws `fingerprint`; true when it was approved.
    pub fn remove(&mut self, fingerprint: &str) -> bool {
        self.fingerprints.remove(fingerprint)
    }

    /// The approved fingerprints, sorted.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.fingerprints.iter().map(String::as_str)
    }

    /// The number of approvals.
    pub fn len(&self) -> usize {
        self.fingerprints.len()
    }

    /// Whether nothing is approved.
    pub fn is_empty(&self) -> bool {
        self.fingerprints.is_empty()
    }
}

/// The approvals file: `approved = ["<sha256 hex>", ...]`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawApprovals {
    approved: Vec<String>,
}

/// Reads the approvals at `path`. A missing file approves nothing, without error. An
/// unreadable or invalid file also approves nothing (each plugin is asked for again,
/// the safe side) and gives the error.
pub fn load_approvals(path: &Path) -> (PluginApprovals, Option<SettingsError>) {
    let invalid = || SettingsError {
        path: path.to_path_buf(),
    };
    let text = match read_small_file(path) {
        Ok(None) => return (PluginApprovals::new(), None),
        Ok(Some(text)) => text,
        Err(()) => return (PluginApprovals::new(), Some(invalid())),
    };
    let raw: RawApprovals = match toml::from_str(&text) {
        Ok(raw) => raw,
        Err(_) => {
            tracing::warn!(path = %path.display(), "approvals file is not valid TOML");
            return (PluginApprovals::new(), Some(invalid()));
        }
    };
    let mut approvals = PluginApprovals::new();
    for fingerprint in &raw.approved {
        if !is_fingerprint(fingerprint) {
            tracing::warn!(path = %path.display(), "approvals file holds an invalid entry");
            return (PluginApprovals::new(), Some(invalid()));
        }
        approvals.insert(fingerprint);
    }
    (approvals, None)
}

/// Writes `approvals` to `path` (mode 0600 on Unix): a temporary file next to it, then
/// a rename, so that a crash never leaves a half-written file.
pub fn save_approvals(path: &Path, approvals: &PluginApprovals) -> io::Result<()> {
    let mut text = String::from(
        "# Exec plugins approved in Kubetaro: SHA-256 fingerprints of the command,\n\
         # its arguments and environment and the kubeconfig file. Written by the app.\n\
         approved = [\n",
    );
    for fingerprint in approvals.iter() {
        text.push_str(&format!("  \"{fingerprint}\",\n"));
    }
    text.push_str("]\n");
    write_private_file(path, &text)
}

/// The last minute `light_minutes`, a key of an app of before, may name (23:59).
const LAST_MINUTE_OF_DAY: u16 = 1439;

/// The minutes of the day of `light_minutes` that were light: from 06:12 to 18:18.
const DAY_MINUTES: std::ops::Range<u16> = 372..1098;

/// The mode of the app, when the user chose one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LightPref {
    /// Day.
    Day,
    /// Night.
    Night,
}

impl LightPref {
    /// Its value in the file.
    fn code(self) -> &'static str {
        match self {
            LightPref::Day => "day",
            LightPref::Night => "night",
        }
    }

    fn from_code(code: &str) -> Option<LightPref> {
        [LightPref::Day, LightPref::Night]
            .into_iter()
            .find(|pref| pref.code() == code)
    }
}

/// The sidebar as the user left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarPref {
    /// Its rail of icons.
    Folded,
    /// Its full width.
    Open,
}

impl SidebarPref {
    /// Its value in the file.
    fn code(self) -> &'static str {
        match self {
            SidebarPref::Folded => "folded",
            SidebarPref::Open => "open",
        }
    }

    fn from_code(code: &str) -> Option<SidebarPref> {
        [SidebarPref::Folded, SidebarPref::Open]
            .into_iter()
            .find(|pref| pref.code() == code)
    }
}

/// What the user picked in the app ([`AppDirs::preferences_file`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Preferences {
    /// The language of the UI (English by default).
    pub language: Locale,
    /// The context opened last in this app; `Some` means the first launch is over
    /// (the launch rule, [`crate::launch`]).
    pub last_context: Option<String>,
    /// The kubeconfig files opened in the app ("Open a kubeconfig file…"), each the
    /// absolute path as picked (no link resolved), oldest first, no duplicate. Read
    /// after the other kubeconfig files at each launch, never as a source of the
    /// `current-context` ([`crate::live::LiveConfig::added_kubeconfig_files`]).
    pub kubeconfig_files: Vec<PathBuf>,
    /// The folders added with "Add folder…" (a plugin not found), each the absolute
    /// path as picked, oldest first, no duplicate: searched for exec plugins and kubectl
    /// after the login-shell `PATH` and `extra_path`
    /// ([`crate::live::LiveConfig::plugin_extra_path`]).
    pub plugin_folders: Vec<PathBuf>,
    /// The mode, light (`day`) or dark (`night`); `None`: the one of the system.
    pub light: Option<LightPref>,
    /// The sidebar, folded or open; `None`: by the width of the window.
    pub sidebar: Option<SidebarPref>,
    /// A notification of the system says each new problem while the window is not in front
    /// ([`crate::issue_news`]). Off until the user turns it on.
    pub notifications: bool,
    /// The image the last debug shell started with; `None`: the usual one
    /// ([`Preferences::debug_image`]).
    pub debug_image: Option<String>,
    /// The groups of differences the page "Compare" does not show.
    pub compare_hidden: BTreeSet<CompareGroup>,
    /// The contexts of the page "All my clusters", in their order.
    pub clusters: Vec<String>,
    /// The newer versions of the app (`[new_version]`). Off until the user turns it on.
    pub new_version: NewVersionPrefs,
    /// The settings of the cluster assistant (`[assistant]`); never the key.
    pub assistant: AssistantPrefs,
    /// The namespaces picked for every list, per context name (`[namespaces]`): each
    /// set sorted and never empty (a context with every namespace has no entry).
    pub namespaces: BTreeMap<String, BTreeSet<String>>,
    /// The Prometheus of each context where the user picked one (`[prometheus]`).
    pub prometheus: BTreeMap<String, kd_api::usage_history::PrometheusTarget>,
}

impl Preferences {
    /// The image the popup of a debug container proposes.
    pub fn debug_image(&self) -> &str {
        self.debug_image.as_deref().unwrap_or(DEFAULT_IMAGE)
    }
}

/// Reads the preferences at `path`. Never fails: a missing file gives the defaults
/// silently; a file that cannot be read or is not valid TOML gives the defaults; a key
/// of the wrong type or an unknown value is ignored alone. Each warning in the log names
/// the file, never its text (see the module documentation).
pub fn load_preferences(path: &Path) -> Preferences {
    read_preferences(path).unwrap_or_default()
}

/// [`load_preferences`], `None` when the file is missing, cannot be read or is not
/// valid TOML.
fn read_preferences(path: &Path) -> Option<Preferences> {
    let text = match read_small_file(path) {
        Ok(Some(text)) => text,
        Ok(None) | Err(()) => return None,
    };
    let table: toml::Table = match toml::from_str(&text) {
        Ok(table) => table,
        Err(error) => {
            let line = error.span().map(|span| line_of(&text, span.start));
            tracing::warn!(path = %path.display(), ?line, "preferences file is not valid TOML");
            return None;
        }
    };
    let ignored = |what: &'static str| {
        tracing::warn!(path = %path.display(), what, "preferences value ignored");
    };
    let mut preferences = Preferences::default();
    match table.get("language") {
        None => {}
        Some(toml::Value::String(code)) => match Locale::from_code(code) {
            Some(language) => preferences.language = language,
            None => ignored("an unknown language"),
        },
        Some(_) => ignored("language is not a string"),
    }
    match table.get("last_context") {
        None => {}
        Some(toml::Value::String(name)) if !name.is_empty() => {
            preferences.last_context = Some(name.clone());
        }
        Some(_) => ignored("last_context is not a context name"),
    }
    preferences.kubeconfig_files = read_paths(
        table.get("kubeconfig_files"),
        MAX_REMEMBERED_KUBECONFIGS,
        || ignored("a kubeconfig file entry"),
        || ignored("kubeconfig_files is not a list"),
    );
    preferences.plugin_folders = read_paths(
        table.get("plugin_folders"),
        MAX_PLUGIN_FOLDERS,
        || ignored("a plugin folder entry"),
        || ignored("plugin_folders is not a list"),
    );
    preferences.light = read_light(&table, &ignored);
    if let Some(value) = table.get("sidebar") {
        preferences.sidebar = value.as_str().and_then(SidebarPref::from_code);
        if preferences.sidebar.is_none() {
            ignored("sidebar is neither folded nor open");
        }
    }
    match table.get("notifications") {
        None => {}
        Some(toml::Value::Boolean(on)) => preferences.notifications = *on,
        Some(_) => ignored("notifications is not a boolean"),
    }
    match table.get("debug_image") {
        None => {}
        Some(toml::Value::String(image)) if is_image_name(image) => {
            preferences.debug_image = Some(image.clone());
        }
        Some(_) => ignored("debug_image is not the name of an image"),
    }
    preferences.compare_hidden = read_groups(table.get("compare_hidden"), &ignored);
    preferences.clusters = read_clusters(table.get("clusters"), &ignored);
    preferences.new_version = NewVersionPrefs::read(table.get("new_version"), &ignored);
    match table.get("assistant") {
        None => {}
        Some(toml::Value::Table(assistant)) => {
            match assistant.get("base_url") {
                None => {}
                Some(toml::Value::String(url)) if !url.is_empty() => {
                    preferences.assistant.base_url = Some(url.clone());
                }
                Some(_) => ignored("assistant.base_url is not a URL"),
            }
            match assistant.get("model") {
                None => {}
                Some(toml::Value::String(model)) if !model.is_empty() => {
                    preferences.assistant.model = Some(model.clone());
                }
                Some(_) => ignored("assistant.model is not a model name"),
            }
            match assistant.get("key_saved") {
                None => {}
                Some(toml::Value::Boolean(saved)) => preferences.assistant.key_saved = *saved,
                Some(_) => ignored("assistant.key_saved is not a boolean"),
            }
        }
        Some(_) => ignored("assistant is not a table"),
    }
    preferences.namespaces = read_namespaces(table.get("namespaces"), &ignored);
    preferences.prometheus = prometheus::read(table.get("prometheus"), &ignored);
    Some(preferences)
}

/// The contexts of `clusters`, each entry read on its own, once each.
fn read_clusters(value: Option<&toml::Value>, ignored: &impl Fn(&'static str)) -> Vec<String> {
    let mut contexts: Vec<String> = Vec::new();
    match value {
        None => {}
        Some(toml::Value::Array(names)) => {
            for name in names {
                match name.as_str() {
                    Some(name) if !name.is_empty() => {
                        if !contexts.iter().any(|own| own == name) {
                            contexts.push(name.to_string());
                        }
                    }
                    _ => ignored("a clusters entry is not the name of a context"),
                }
            }
        }
        Some(_) => ignored("clusters is not a list"),
    }
    contexts
}

/// The groups of `compare_hidden`, each entry read on its own.
fn read_groups(
    value: Option<&toml::Value>,
    ignored: &impl Fn(&'static str),
) -> BTreeSet<CompareGroup> {
    let mut groups = BTreeSet::new();
    match value {
        None => {}
        Some(toml::Value::Array(names)) => {
            for name in names {
                match name.as_str().and_then(CompareGroup::of_id) {
                    Some(group) => {
                        groups.insert(group);
                    }
                    None => ignored("a compare_hidden entry"),
                }
            }
        }
        Some(_) => ignored("compare_hidden is not a list"),
    }
    groups
}

/// The light of `preferences.toml`: `light`, else the light of the hour an app of before
/// wrote (`light_minutes`), which is not a mistake and has no warning.
fn read_light(table: &toml::Table, ignored: &impl Fn(&'static str)) -> Option<LightPref> {
    if let Some(value) = table.get("light") {
        let light = value.as_str().and_then(LightPref::from_code);
        if light.is_none() {
            ignored("light is neither day nor night");
        }
        return light;
    }
    let minute = table.get("light_minutes")?.as_integer();
    let Some(minute) = minute.and_then(minute_of_day) else {
        ignored("light_minutes is not a minute of the day");
        return None;
    };
    Some(if DAY_MINUTES.contains(&minute) {
        LightPref::Day
    } else {
        LightPref::Night
    })
}

/// `minutes` as a minute of the day, `None` when there is no such minute.
fn minute_of_day(minutes: i64) -> Option<u16> {
    u16::try_from(minutes)
        .ok()
        .filter(|minutes| *minutes <= LAST_MINUTE_OF_DAY)
}

/// The `[namespaces]` table of `preferences.toml`, each entry read on its own: a context
/// name that is empty or too long ([`MAX_SAVED_NAME_BYTES`]), a value that is not a
/// list, a namespace that is not a namespace name, every namespace after the
/// [`MAX_SAVED_NAMESPACES`]th and every context after the
/// [`MAX_SAVED_NAMESPACE_CONTEXTS`]th are skipped (`ignored`); a context left with no
/// namespace has no entry.
fn read_namespaces(
    value: Option<&toml::Value>,
    ignored: &impl Fn(&'static str),
) -> BTreeMap<String, BTreeSet<String>> {
    let mut contexts = BTreeMap::new();
    let entries = match value {
        None => return contexts,
        Some(toml::Value::Table(entries)) => entries,
        Some(_) => {
            ignored("namespaces is not a table");
            return contexts;
        }
    };
    for (context, names) in entries {
        if context.is_empty() || !fits_the_file(context) {
            ignored("a namespaces entry of a context name the file cannot keep");
            continue;
        }
        if contexts.len() >= MAX_SAVED_NAMESPACE_CONTEXTS {
            ignored("a namespaces entry after the cap");
            continue;
        }
        let Some(names) = names.as_array() else {
            ignored("a namespaces entry is not a list");
            continue;
        };
        let mut picked = BTreeSet::new();
        for name in names {
            match name.as_str() {
                Some(name)
                    if kd_api::view::is_namespace_name(name)
                        && picked.len() < MAX_SAVED_NAMESPACES =>
                {
                    picked.insert(name.to_string());
                }
                _ => ignored("a namespace entry"),
            }
        }
        if !picked.is_empty() {
            contexts.insert(context.clone(), picked);
        }
    }
    contexts
}

/// The paths of a list of `preferences.toml` (`kubeconfig_files`, `plugin_folders`),
/// each entry read on its own: one that is not a string, that the file cannot keep
/// ([`can_remember`]) or that repeats an earlier one is skipped (`entry_ignored`), and
/// so is every entry after the `max`th; a value that is not a list gives none
/// (`list_ignored`).
fn read_paths(
    value: Option<&toml::Value>,
    max: usize,
    entry_ignored: impl Fn(),
    list_ignored: impl Fn(),
) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    match value {
        None => {}
        Some(toml::Value::Array(entries)) => {
            for entry in entries {
                match entry.as_str().map(PathBuf::from) {
                    Some(path)
                        if can_remember(&path) && !paths.contains(&path) && paths.len() < max =>
                    {
                        paths.push(path);
                    }
                    _ => entry_ignored(),
                }
            }
        }
        Some(_) => list_ignored(),
    }
    paths
}

/// The longest context name the file keeps (`last_context`).
/// A longer one holds for the run only: written, it could take the file over the size
/// [`load_preferences`] reads, and every preference would be lost at the next launch.
/// A `last_context` that long never replaces the one the file holds
/// ([`PreferencesWriter`]): the first launch stays over.
pub const MAX_SAVED_NAME_BYTES: usize = 4096;

/// Whether the file keeps the context name `name` ([`MAX_SAVED_NAME_BYTES`]).
fn fits_the_file(name: &str) -> bool {
    name.len() <= MAX_SAVED_NAME_BYTES
}

/// The most contexts of `clusters` the file keeps.
const MAX_SAVED_CLUSTERS: usize = 100;

/// The most contexts whose namespaces the file keeps (`[namespaces]`). The namespaces
/// of one more context hold for the run only, until an entry is removed (every
/// namespace picked again for one of them). It keeps the file small.
pub const MAX_SAVED_NAMESPACE_CONTEXTS: usize = 50;

/// The most namespaces the file keeps for one context (`[namespaces]`); at load, the
/// entries after this many are skipped.
pub const MAX_SAVED_NAMESPACES: usize = 50;

/// The longest kubeconfig path the file keeps (`kubeconfig_files`), in bytes.
pub const MAX_SAVED_PATH_BYTES: usize = 4096;

/// The most kubeconfig files opened in the app ("Open a kubeconfig file…"): the
/// remembered ones and the ones of this run only together. One more is refused
/// (`auth.kubeconfig_too_many_files`) until one is forgotten; at load, the entries after
/// this many are skipped. It keeps the picker short and the file small.
pub const MAX_REMEMBERED_KUBECONFIGS: usize = 20;

/// The most plugin folders added in the app ("Add folder…"). One more is refused
/// (`auth.plugin_too_many_folders`) until one is removed from the file by hand; at load,
/// the entries after this many are skipped. It keeps the search of a plugin short and
/// the file small.
pub const MAX_PLUGIN_FOLDERS: usize = 20;

/// Whether `preferences.toml` can keep the path `path` (`kubeconfig_files`,
/// `plugin_folders`):
/// an absolute path, valid UTF-8, not empty, without a NUL byte, at most
/// [`MAX_SAVED_PATH_BYTES`] bytes. Any other path (a non-UTF-8 path on Linux, a longer
/// one) is never written: it holds for the run only. A NUL byte (TOML allows `\u0000`,
/// so only a hand edit holds one) names no file, and a command line cannot carry it:
/// kept, it would stop the relaunch after a core panic (`--added-kubeconfig`).
pub fn can_remember(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|text| {
            !text.is_empty() && !text.contains('\0') && text.len() <= MAX_SAVED_PATH_BYTES
        })
}

/// `preferences.toml` as written: serialized by the `toml` crate, never by pasting a
/// name into a format string.
#[derive(Serialize)]
struct WrittenPreferences<'a> {
    language: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_context: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    kubeconfig_files: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    plugin_folders: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    light: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sidebar: Option<&'a str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    notifications: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    debug_image: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    compare_hidden: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    clusters: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_version: Option<WrittenNewVersion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assistant: Option<WrittenAssistant<'a>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    namespaces: BTreeMap<&'a str, Vec<&'a str>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    prometheus: BTreeMap<&'a str, String>,
}

/// The `[assistant]` table as written (never the key).
#[derive(Serialize)]
struct WrittenAssistant<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    base_url: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    key_saved: bool,
}

/// The comment the file starts with (fixed text: no value of the user).
const PREFERENCES_HEADER: &str = "\
# Preferences of Kubetaro, written by the app (settings.toml is the file
# to edit by hand).
# language: \"en\" (default), \"fr\", \"es\", \"de\" or \"pt\".
# last_context: the context opened last (set: the first launch is over).
# kubeconfig_files: files opened with \"Open a kubeconfig file…\", read after the
# others at each launch (never their current-context).
# plugin_folders: folders added with \"Add folder…\" (a plugin not found), searched
# for exec plugins after the PATH and extra_path (remove one here by hand).
# light: \"day\" (light) or \"night\" (dark); without it, the mode of the system.
# sidebar: \"folded\" or \"open\" (absent: by the width of the window).
# notifications: true says each new problem while the window is not in front.
# debug_image: the image of the debug containers (absent: busybox:1.36).
# compare_hidden: the groups of differences the page \"Compare\" does not show.
# clusters: the contexts of the page \"All my clusters\".
# [new_version]: on = true asks GitHub for the latest version of Kubetaro, once a day
# at most (checked: the last time; latest: its answer; dismissed: not shown again).
# [assistant]: base URL and model of the cluster assistant (the API key is
# never in this file).
# [namespaces]: the namespaces picked for every list, per context (restored when
# the context is opened again).
# [prometheus]: the Service whose Prometheus gives the past of the CPU and memory, per
# context (namespace/service:port; without it, none is asked).
";

/// The text of `preferences`, as [`save_preferences`] writes it. A `last_context` longer
/// than [`MAX_SAVED_NAME_BYTES`] is left out (a warning, without the name); a writer
/// keeps the `last_context` the file holds instead ([`merged_preferences`]). A
/// kubeconfig path the file cannot keep ([`can_remember`]) is left out too (a warning
/// with their count, never the path).
fn preferences_text(preferences: &Preferences) -> io::Result<String> {
    let last_context = preferences
        .last_context
        .as_deref()
        .filter(|name| fits_the_file(name));
    if last_context.is_none() && preferences.last_context.is_some() {
        tracing::warn!(
            limit = MAX_SAVED_NAME_BYTES,
            "context name too long for the preferences file: kept for this run only"
        );
    }
    let kubeconfig_files = kept_paths(&preferences.kubeconfig_files, "kubeconfig paths");
    let plugin_folders = kept_paths(&preferences.plugin_folders, "plugin folders");
    let assistant = (!preferences.assistant.is_empty()).then_some(WrittenAssistant {
        base_url: preferences.assistant.base_url.as_deref(),
        model: preferences.assistant.model.as_deref(),
        key_saved: preferences.assistant.key_saved,
    });
    let namespaces: BTreeMap<&str, Vec<&str>> = preferences
        .namespaces
        .iter()
        .filter(|(context, names)| {
            !context.is_empty() && fits_the_file(context) && !names.is_empty()
        })
        .take(MAX_SAVED_NAMESPACE_CONTEXTS)
        .map(|(context, names)| {
            let names = names
                .iter()
                .map(String::as_str)
                .take(MAX_SAVED_NAMESPACES)
                .collect();
            (context.as_str(), names)
        })
        .collect();
    let written = WrittenPreferences {
        language: preferences.language.code(),
        last_context,
        kubeconfig_files,
        plugin_folders,
        light: preferences.light.map(LightPref::code),
        sidebar: preferences.sidebar.map(SidebarPref::code),
        notifications: preferences.notifications,
        debug_image: preferences.debug_image.as_deref(),
        compare_hidden: preferences
            .compare_hidden
            .iter()
            .map(|group| group.id())
            .collect(),
        clusters: preferences
            .clusters
            .iter()
            .map(String::as_str)
            .filter(|name| fits_the_file(name))
            .take(MAX_SAVED_CLUSTERS)
            .collect(),
        new_version: preferences.new_version.written(),
        assistant,
        namespaces,
        prometheus: prometheus::written(&preferences.prometheus),
    };
    let body = toml::to_string(&written).map_err(io::Error::other)?;
    let mut text = String::from(PREFERENCES_HEADER);
    text.push_str(&body);
    Ok(text)
}

/// The paths of `paths` the file can keep ([`can_remember`]), as text. The others are
/// left out with a warning that gives their count and `what` they are, never a path.
fn kept_paths<'a>(paths: &'a [PathBuf], what: &'static str) -> Vec<&'a str> {
    let kept: Vec<&str> = paths
        .iter()
        .filter(|path| can_remember(path))
        .filter_map(|path| path.to_str())
        .collect();
    let left_out = paths.len() - kept.len();
    if left_out > 0 {
        tracing::warn!(
            left_out,
            what,
            limit = MAX_SAVED_PATH_BYTES,
            "paths the preferences file cannot keep: kept for this run only"
        );
    }
    kept
}

/// Writes `preferences` to `path` (mode 0600 on Unix), like [`save_approvals`]: a
/// temporary file next to it, then a rename. The folder is created when missing. A text
/// larger than [`load_preferences`] reads is refused (`InvalidInput`): the file keeps
/// its previous value rather than one the next launch would throw away whole.
pub fn save_preferences(path: &Path, preferences: &Preferences) -> io::Result<()> {
    let text = preferences_text(preferences)?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "preferences larger than the file limit",
        ));
    }
    write_private_file(path, &text)
}

/// The preferences to write: `mine` (this writer's value) where it changed since
/// `base` (what it last read or wrote), else `theirs` (the file now, which another
/// window may have changed since): a window never writes back an old value of a key
/// it did not change. A `last_context` too
/// long for the file ([`MAX_SAVED_NAME_BYTES`]) would be left out of it: it never
/// replaces the one the file holds, which marks that the first launch is over
/// ([`crate::launch`]). The kubeconfig files and the plugin folders: the list of
/// `theirs` without the paths this writer removed since `base`, then the paths it added
/// since `base` that `theirs` lacks, in this writer's order ([`merged_paths`]).
fn merged_preferences(base: &Preferences, mine: &Preferences, theirs: &Preferences) -> Preferences {
    let language = if mine.language != base.language {
        mine.language
    } else {
        theirs.language
    };
    let last_context = if mine.last_context != base.last_context
        && mine.last_context.as_deref().is_none_or(fits_the_file)
    {
        mine.last_context.clone()
    } else {
        theirs.last_context.clone()
    };
    let kubeconfig_files = merged_paths(
        &base.kubeconfig_files,
        &mine.kubeconfig_files,
        &theirs.kubeconfig_files,
    );
    let plugin_folders = merged_paths(
        &base.plugin_folders,
        &mine.plugin_folders,
        &theirs.plugin_folders,
    );
    let pick = |mine_changed: bool| if mine_changed { mine } else { theirs };
    let light = pick(mine.light != base.light).light;
    let sidebar = pick(mine.sidebar != base.sidebar).sidebar;
    let notifications = pick(mine.notifications != base.notifications).notifications;
    let debug_image = pick(mine.debug_image != base.debug_image)
        .debug_image
        .clone();
    let compare_hidden = pick(mine.compare_hidden != base.compare_hidden)
        .compare_hidden
        .clone();
    let clusters = pick(mine.clusters != base.clusters).clusters.clone();
    let new_version =
        NewVersionPrefs::merged(&base.new_version, &mine.new_version, &theirs.new_version);
    // The assistant fields merge one by one, like `language`.
    let assistant = AssistantPrefs {
        base_url: pick(mine.assistant.base_url != base.assistant.base_url)
            .assistant
            .base_url
            .clone(),
        model: pick(mine.assistant.model != base.assistant.model)
            .assistant
            .model
            .clone(),
        key_saved: pick(mine.assistant.key_saved != base.assistant.key_saved)
            .assistant
            .key_saved,
    };
    // The namespaces merge context by context: those this writer changed, else the
    // file's.
    let mut namespaces = theirs.namespaces.clone();
    let contexts: BTreeSet<&String> = base
        .namespaces
        .keys()
        .chain(mine.namespaces.keys())
        .collect();
    for context in contexts {
        let picked = mine.namespaces.get(context);
        if picked == base.namespaces.get(context) {
            continue;
        }
        match picked {
            Some(picked) => {
                namespaces.insert(context.clone(), picked.clone());
            }
            None => {
                namespaces.remove(context);
            }
        }
    }
    Preferences {
        language,
        last_context,
        kubeconfig_files,
        plugin_folders,
        light,
        sidebar,
        notifications,
        debug_image,
        compare_hidden,
        clusters,
        new_version,
        assistant,
        namespaces,
        prometheus: prometheus::merged(&base.prometheus, &mine.prometheus, &theirs.prometheus),
    }
}

/// A list of paths of the file, merged: `theirs` (the file now) without the paths this
/// writer removed since `base`, then the paths it added since `base` that `theirs` lacks,
/// in this writer's order (`mine`).
fn merged_paths(base: &[PathBuf], mine: &[PathBuf], theirs: &[PathBuf]) -> Vec<PathBuf> {
    let removed = |path: &PathBuf| base.contains(path) && !mine.contains(path);
    let mut merged: Vec<PathBuf> = theirs
        .iter()
        .filter(|path| !removed(path))
        .cloned()
        .collect();
    for path in mine {
        if !base.contains(path) && !merged.contains(path) {
            merged.push(path.clone());
        }
    }
    merged
}

/// Saves the preferences off the caller's thread (the UI thread never waits for the
/// disk) and keeps the value the app uses.
///
/// The writer holds the current preferences ([`PreferencesWriter::current`]): each
/// change ([`PreferencesWriter::set_language`], [`PreferencesWriter::set_last_context`],
/// [`PreferencesWriter::remember_kubeconfig_file`],
/// [`PreferencesWriter::forget_kubeconfig_file`],
/// [`PreferencesWriter::remember_plugin_folder`], [`PreferencesWriter::update`]) edits that
/// value and writes the whole of it, so a change of one key never loses another. Each
/// write runs on a thread of its own, one at a time, and the last value wins: two quick
/// changes never leave the older one in the file. A write that fails is only logged
/// (`warn`): the choice holds for this run. Clones share the same value: the app keeps
/// one writer per file.
///
/// Each write reads the file again first and keeps what another window wrote there
/// for the keys this writer did not change (a second window next to the first one has a
/// writer of its own): only the changed keys replace what the file holds. A
/// `last_context` too long for the file ([`MAX_SAVED_NAME_BYTES`]) holds in memory only
/// and never replaces the one the file holds: the first launch stays over.
#[derive(Debug, Clone)]
pub struct PreferencesWriter {
    path: PathBuf,
    /// The value the app uses.
    current: Arc<Mutex<Preferences>>,
    /// This writer's value as it last read or wrote the file: a key that differs from
    /// it was changed here.
    base: Arc<Mutex<Preferences>>,
    /// The value not written yet, if any.
    latest: Arc<Mutex<Option<Preferences>>>,
    /// Held while a thread writes.
    writing: Arc<Mutex<()>>,
}

impl PreferencesWriter {
    /// A writer of the preferences file at `path` ([`AppDirs::preferences_file`]),
    /// starting from what the file holds now (read once, here: [`load_preferences`]).
    pub fn new(path: PathBuf) -> PreferencesWriter {
        let preferences = load_preferences(&path);
        PreferencesWriter::with_preferences(path, preferences)
    }

    /// A writer of the file at `path` starting from `preferences` (nothing is read).
    pub fn with_preferences(path: PathBuf, preferences: Preferences) -> PreferencesWriter {
        PreferencesWriter {
            path,
            base: Arc::new(Mutex::new(preferences.clone())),
            current: Arc::new(Mutex::new(preferences)),
            latest: Arc::new(Mutex::new(None)),
            writing: Arc::new(Mutex::new(())),
        }
    }

    /// The file written.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The preferences as the app uses them (memory only).
    pub fn current(&self) -> Preferences {
        match self.current.lock() {
            Ok(current) => current.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Replaces every preference with `preferences` and writes them on a new thread.
    /// Returns that thread (tests and the start of a host join it), or `None` when it
    /// could not start (logged; nothing is written).
    pub fn save(&self, preferences: Preferences) -> Option<std::thread::JoinHandle<()>> {
        self.update(|current| *current = preferences)
    }

    /// Changes the current preferences with `change` and writes them on a new thread;
    /// `None` when nothing changed (nothing is written) or the thread could not start.
    pub fn update(
        &self,
        change: impl FnOnce(&mut Preferences),
    ) -> Option<std::thread::JoinHandle<()>> {
        {
            let mut current = match self.current.lock() {
                Ok(current) => current,
                Err(poisoned) => poisoned.into_inner(),
            };
            let before = current.clone();
            change(&mut current);
            if *current == before {
                return None;
            }
            // Under the lock of `current`: the pending value is always the newest one.
            if let Ok(mut latest) = self.latest.lock() {
                *latest = Some(current.clone());
            }
        }
        let writer = self.clone();
        let spawned = std::thread::Builder::new()
            .name("kd-preferences".to_string())
            .spawn(move || writer.write_latest());
        match spawned {
            Ok(thread) => Some(thread),
            Err(error) => {
                tracing::warn!(%error, "the preferences cannot be saved: no thread");
                None
            }
        }
    }

    /// Sets the settings of the cluster assistant (never the key: it goes to the key
    /// store, [`crate::assistant::ApiKeyStore`]).
    pub fn set_assistant(&self, assistant: AssistantPrefs) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.assistant = assistant)
    }

    /// Sets the language of the UI.
    pub fn set_language(&self, language: Locale) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.language = language)
    }

    /// Records the mode the user chose, or gives it back to the system (`None`).
    pub fn set_light(&self, light: Option<LightPref>) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.light = light)
    }

    /// Records the sidebar as the user left it, or gives it back to the width of the
    /// window (`None`).
    pub fn set_sidebar(&self, sidebar: Option<SidebarPref>) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.sidebar = sidebar)
    }

    /// Turns the notifications of the new problems on or off.
    pub fn set_notifications(&self, on: bool) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.notifications = on)
    }

    /// Records the groups of differences the page "Compare" does not show.
    pub fn set_compare_hidden(
        &self,
        groups: &BTreeSet<CompareGroup>,
    ) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.compare_hidden.clone_from(groups))
    }

    /// Records the contexts of the page "All my clusters".
    pub fn set_clusters(&self, contexts: &[String]) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.clusters = contexts.to_vec())
    }

    /// Records the image a debug shell started with. Nothing is written when it is the one kept.
    pub fn set_debug_image(&self, image: &str) -> Option<std::thread::JoinHandle<()>> {
        if self.current().debug_image() == image {
            return None;
        }
        let image = (image != DEFAULT_IMAGE).then(|| image.to_string());
        self.update(|preferences| preferences.debug_image = image)
    }

    /// The namespaces picked for every list in `context` (empty: every namespace, or
    /// none saved).
    pub fn namespaces(&self, context: &str) -> BTreeSet<String> {
        match self.current.lock() {
            Ok(current) => current.namespaces.get(context).cloned(),
            Err(poisoned) => poisoned.into_inner().namespaces.get(context).cloned(),
        }
        .unwrap_or_default()
    }

    /// Records the namespaces picked for every list in `context` (empty: every
    /// namespace, the entry goes away) and writes them on a new thread. `None` when
    /// nothing changed, when `context` is empty, or when the file already keeps
    /// [`MAX_SAVED_NAMESPACE_CONTEXTS`] other contexts (the choice holds for the run).
    pub fn set_namespaces(
        &self,
        context: &str,
        namespaces: &BTreeSet<String>,
    ) -> Option<std::thread::JoinHandle<()>> {
        if context.is_empty() {
            return None;
        }
        self.update(|preferences| {
            if namespaces.is_empty() {
                preferences.namespaces.remove(context);
            } else if preferences.namespaces.contains_key(context)
                || preferences.namespaces.len() < MAX_SAVED_NAMESPACE_CONTEXTS
            {
                preferences
                    .namespaces
                    .insert(context.to_string(), namespaces.clone());
            }
        })
    }

    /// Records `context` as the context opened last: its presence ends the first
    /// launch ([`crate::launch`]). A live host calls it, and waits for the thread,
    /// before its start returns.
    pub fn set_last_context(&self, context: &str) -> Option<std::thread::JoinHandle<()>> {
        if context.is_empty() {
            return None;
        }
        self.update(|preferences| preferences.last_context = Some(context.to_string()))
    }

    /// Remembers the kubeconfig file `path` (an absolute path, "Open a kubeconfig
    /// file…"): appended to [`Preferences::kubeconfig_files`] and written on a new thread
    /// (the caller may join it). `None` when the file cannot keep the path
    /// ([`can_remember`]), when it is listed already (nothing is written) or when the
    /// thread could not start. Never ends the first launch (only `last_context` does).
    pub fn remember_kubeconfig_file(&self, path: &Path) -> Option<std::thread::JoinHandle<()>> {
        if !can_remember(path) {
            return None;
        }
        self.update(|preferences| {
            if !preferences.kubeconfig_files.iter().any(|file| file == path) {
                preferences.kubeconfig_files.push(path.to_path_buf());
            }
        })
    }

    /// Forgets the kubeconfig file `path` ("Forget" in the picker): removed from
    /// [`Preferences::kubeconfig_files`] and written on a new thread. `None` when it is
    /// not listed (nothing is written) or the thread could not start. The file on disk
    /// is never touched.
    pub fn forget_kubeconfig_file(&self, path: &Path) -> Option<std::thread::JoinHandle<()>> {
        self.update(|preferences| preferences.kubeconfig_files.retain(|file| file != path))
    }

    /// Remembers the plugin folder `path` (an absolute path, "Add folder…"): appended
    /// to [`Preferences::plugin_folders`] and written on a new thread (the caller may
    /// join it). `None` when the file cannot keep the path ([`can_remember`]), when it
    /// is listed already (nothing is written) or when the thread could not start. The
    /// cap ([`MAX_PLUGIN_FOLDERS`]) is the caller's
    /// ([`crate::live::LiveConfig::add_plugin_folder`]).
    pub fn remember_plugin_folder(&self, path: &Path) -> Option<std::thread::JoinHandle<()>> {
        if !can_remember(path) {
            return None;
        }
        self.update(|preferences| {
            if !preferences
                .plugin_folders
                .iter()
                .any(|folder| folder == path)
            {
                preferences.plugin_folders.push(path.to_path_buf());
            }
        })
    }

    /// Writes the value not written yet, if another thread has not already, merged
    /// with what the file holds now ([`merged_preferences`]; a file that is missing or
    /// cannot be read is replaced by this writer's value).
    fn write_latest(&self) {
        let _writing = self.writing.lock();
        let Some(mine) = self.latest.lock().ok().and_then(|mut latest| latest.take()) else {
            return;
        };
        let lock_base = || match self.base.lock() {
            Ok(base) => base,
            Err(poisoned) => poisoned.into_inner(),
        };
        let written = match read_preferences(&self.path) {
            Some(theirs) => merged_preferences(&lock_base(), &mine, &theirs),
            None => mine.clone(),
        };
        match save_preferences(&self.path, &written) {
            Ok(()) => *lock_base() = mine,
            Err(error) => {
                tracing::warn!(path = %self.path.display(), %error, "preferences file not written");
            }
        }
    }
}

/// Writes `text` to `path` (mode 0600 on Unix), creating its folder (mode 0700): a
/// temporary file next to it, then a rename, so that a crash never leaves a half-written
/// file.
pub(crate) fn write_private_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        create_private_dir(folder)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    // A failed write or rename leaves no temporary file behind.
    let renamed = written.and_then(|()| std::fs::rename(&temporary, path));
    if renamed.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    renamed
}

/// Whether `text` is a SHA-256 hex digest in lower case.
fn is_fingerprint(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The text of `path`: `None` when the file does not exist, `Err` when it cannot be
/// read, is larger than [`MAX_FILE_BYTES`] or is not UTF-8.
pub(crate) fn read_small_file(path: &Path) -> Result<Option<String>, ()> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            tracing::warn!(path = %path.display(), "settings file cannot be read");
            return Err(());
        }
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        tracing::warn!(path = %path.display(), "settings file is not a small regular file");
        return Err(());
    }
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(_) => {
            tracing::warn!(path = %path.display(), "settings file cannot be read as UTF-8");
            Err(())
        }
    }
}

/// The 1-based line of byte `offset` in `text`.
fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes()
        .iter()
        .take(offset)
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/home/test")
    }

    /// What a line gives, and how many warnings it takes: an hour of an app of before is
    /// not a mistake.
    #[test]
    fn the_light_is_read_from_its_key_else_from_the_hour_of_before() {
        use LightPref::{Day, Night};
        for (text, light, warnings) in [
            ("", None, 0),
            ("light = \"day\"", Some(Day), 0),
            ("light = \"night\"", Some(Night), 0),
            ("light_minutes = 0", Some(Night), 0),
            ("light_minutes = 371", Some(Night), 0),
            ("light_minutes = 372", Some(Day), 0),
            ("light_minutes = 1097", Some(Day), 0),
            ("light_minutes = 1098", Some(Night), 0),
            ("light_minutes = 1439", Some(Night), 0),
            ("light = \"day\"\nlight_minutes = 1170", Some(Day), 0),
            // A wrong value is ignored alone, and the other key does not stand in for it.
            ("light = \"noon\"\nlight_minutes = 1170", None, 1),
            ("light = 780", None, 1),
            ("light_minutes = 1440", None, 1),
            ("light_minutes = -1", None, 1),
            ("light_minutes = \"19:30\"", None, 1),
        ] {
            let table: toml::Table = toml::from_str(text).expect("valid TOML");
            let count = std::cell::Cell::new(0);
            let read = read_light(&table, &|_| count.set(count.get() + 1));
            assert_eq!((read, count.get()), (light, warnings), "{text}");
        }
    }

    /// The folder may have another name, or not be there: a file is never saved to a folder that
    /// was guessed.
    #[cfg(unix)]
    #[test]
    fn the_downloads_folder_is_the_one_the_user_has() {
        let temp = tempfile::tempdir().expect("a folder");
        let home = temp.path().to_path_buf();
        let downloads = |platform, variable: Option<&Path>| {
            downloads_dir_for(platform, |name| match name {
                "HOME" => Some(home.clone().into_os_string()),
                "XDG_DOWNLOAD_DIR" => variable.map(|path| path.as_os_str().to_owned()),
                _ => None,
            })
        };
        let folder = |name: &str| {
            let folder = home.join(name);
            std::fs::create_dir_all(&folder).expect("a folder");
            folder
        };
        let names = |line: &str| {
            let text = format!("# Written by hand\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\n{line}\n");
            std::fs::write(folder(".config").join("user-dirs.dirs"), text).expect("a file");
        };
        for platform in [Platform::MacOs, Platform::Linux, Platform::Windows] {
            assert_eq!(downloads(platform, None), None, "{platform:?}");
        }
        let guessed = folder("Downloads");
        for platform in [Platform::MacOs, Platform::Linux, Platform::Windows] {
            assert_eq!(downloads(platform, None), Some(guessed.clone()));
        }

        // The file names one that is not there, then one that is.
        names(r#"XDG_DOWNLOAD_DIR="$HOME/Téléchargements \$2""#);
        assert_eq!(downloads(Platform::Linux, None), Some(guessed.clone()));
        let own = folder("Téléchargements $2");
        assert_eq!(downloads(Platform::Linux, None), Some(own.clone()));
        assert_eq!(downloads(Platform::MacOs, None), Some(guessed.clone()));
        names(&format!("XDG_DOWNLOAD_DIR=\"{}\"", guessed.display()));
        assert_eq!(downloads(Platform::Linux, None), Some(guessed.clone()));
        // The home folder says that there is none, and the others are no path: the usual one.
        for none in ["\"$HOME/\"", "\"$HOME\"", "\"Downloads\"", "Downloads", ""] {
            names(&format!("XDG_DOWNLOAD_DIR={none}"));
            assert_eq!(downloads(Platform::Linux, None), Some(guessed.clone()));
        }

        // The variable comes first.
        let variable = Some(own.as_path());
        assert_eq!(downloads(Platform::Linux, variable), Some(own.clone()));
        assert_eq!(
            downloads(Platform::Linux, Some(Path::new("elsewhere"))),
            Some(guessed)
        );
    }

    #[test]
    fn macos_folders_live_in_the_library() {
        let dirs = app_dirs_for(Platform::MacOs, Path::new("/Users/test"), |_| {
            Some("/ignored".to_string())
        });
        let support = PathBuf::from("/Users/test/Library/Application Support/kubetaro");
        assert_eq!(dirs.config, support);
        assert_eq!(dirs.data, support);
        assert_eq!(
            dirs.cache,
            PathBuf::from("/Users/test/Library/Caches/kubetaro")
        );
        assert_eq!(
            dirs.logs,
            PathBuf::from("/Users/test/Library/Logs/kubetaro")
        );
        assert_eq!(dirs.settings_file(), support.join("settings.toml"));
        assert_eq!(dirs.lock_file(), support.join("instance.lock"));
    }

    // A path of Unix is not absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn linux_folders_follow_xdg_with_defaults() {
        let defaults = app_dirs_for(Platform::Linux, &home(), |_| None);
        assert_eq!(
            defaults.config,
            PathBuf::from("/home/test/.config/kubetaro")
        );
        assert_eq!(
            defaults.data,
            PathBuf::from("/home/test/.local/share/kubetaro")
        );
        assert_eq!(defaults.cache, PathBuf::from("/home/test/.cache/kubetaro"));
        assert_eq!(
            defaults.logs,
            PathBuf::from("/home/test/.local/state/kubetaro/logs")
        );

        let set = app_dirs_for(Platform::Linux, &home(), |name| match name {
            "XDG_CONFIG_HOME" => Some("/x/config".to_string()),
            "XDG_DATA_HOME" => Some("/x/data".to_string()),
            "XDG_CACHE_HOME" => Some("/x/cache".to_string()),
            "XDG_STATE_HOME" => Some("/x/state".to_string()),
            _ => None,
        });
        assert_eq!(set.config, PathBuf::from("/x/config/kubetaro"));
        assert_eq!(set.data, PathBuf::from("/x/data/kubetaro"));
        assert_eq!(set.cache, PathBuf::from("/x/cache/kubetaro"));
        assert_eq!(set.logs, PathBuf::from("/x/state/kubetaro/logs"));
    }

    #[test]
    fn relative_or_empty_xdg_values_are_ignored() {
        for value in ["", "relative/state"] {
            let dirs = app_dirs_for(Platform::Linux, &home(), |_| Some(value.to_string()));
            assert_eq!(
                dirs,
                app_dirs_for(Platform::Linux, &home(), |_| None),
                "{value}"
            );
        }
    }

    #[test]
    fn the_home_of_windows_is_the_user_profile() {
        let profile = |name: &str| (name == "USERPROFILE").then(|| OsString::from("/c/Users/a"));
        assert_eq!(
            home_dir_for(Platform::Windows, profile),
            Some(PathBuf::from("/c/Users/a"))
        );
        assert_eq!(home_dir_for(Platform::Linux, profile), None);
        let both = |name: &str| {
            Some(OsString::from(if name == "HOME" {
                ""
            } else {
                "/c/Users/a"
            }))
        };
        assert_eq!(home_dir_for(Platform::MacOs, both), None);
        assert_eq!(
            home_dir_for(Platform::Windows, both),
            Some(PathBuf::from("/c/Users/a"))
        );
    }

    #[test]
    fn windows_folders_use_appdata() {
        let dirs = app_dirs_for(
            Platform::Windows,
            Path::new("/c/Users/test"),
            |name| match name {
                "APPDATA" => Some("/c/Users/test/AppData/Roaming".to_string()),
                _ => None,
            },
        );
        assert_eq!(
            dirs.config,
            PathBuf::from("/c/Users/test/AppData/Roaming/kubetaro")
        );
        assert_eq!(
            dirs.cache,
            PathBuf::from("/c/Users/test/AppData/Local/kubetaro/cache")
        );
    }

    #[test]
    fn current_platform_matches_the_build() {
        let platform = Platform::current();
        if cfg!(target_os = "macos") {
            assert_eq!(platform, Platform::MacOs);
        } else if cfg!(target_os = "linux") {
            assert_eq!(platform, Platform::Linux);
        } else if cfg!(windows) {
            assert_eq!(platform, Platform::Windows);
        }
    }

    fn raw(text: &str) -> Result<Settings, Invalid> {
        let raw: RawSettings = toml::from_str(text).map_err(|_| Invalid::ExecShell)?;
        raw.into_settings()
    }

    // A path of Unix is not absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn every_key_is_read() {
        let settings = raw(r#"
            exec_shell = { kubectl_debug = "kubectl debug -it {pod} --image=busybox" }
            terminal_command = "open -a iTerm {script}"
            extra_path = ["/opt/homebrew/bin", "/usr/local/bin"]
            namespace_cap = 80
            extra_kubeconfigs = ["/kubeconfigs"]
            unknown_key = true
        "#);
        assert_eq!(
            settings,
            Ok(Settings {
                exec_shell: ExecShell::KubectlDebug(
                    "kubectl debug -it {pod} --image=busybox".to_string()
                ),
                terminal_command: Some("open -a iTerm {script}".to_string()),
                extra_path: vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()],
                namespace_cap: 80,
                extra_kubeconfigs: vec!["/kubeconfigs".into()],
            })
        );
        assert_eq!(
            raw("exec_shell = \"bash\"").map(|s| s.exec_shell),
            Ok(ExecShell::Bash)
        );
        assert_eq!(raw(""), Ok(Settings::default()));
    }

    #[test]
    fn invalid_values_are_refused() {
        assert_eq!(raw("exec_shell = \"fish\""), Err(Invalid::ExecShell));
        assert_eq!(
            raw("exec_shell = { kubectl_debug = \" \" }"),
            Err(Invalid::ExecShell)
        );
        assert_eq!(
            raw("terminal_command = \"open -a Terminal\""),
            Err(Invalid::TerminalCommand)
        );
        assert_eq!(raw("namespace_cap = 0"), Err(Invalid::NamespaceCap));
        assert_eq!(raw("extra_path = [\"bin\"]"), Err(Invalid::RelativePath));
        assert_eq!(
            raw("extra_kubeconfigs = [\"~/kube\"]"),
            Err(Invalid::RelativePath)
        );
    }

    #[test]
    fn fingerprints_are_sha256_hex() {
        let mut approvals = PluginApprovals::new();
        assert!(!approvals.insert("ABC"));
        assert!(!approvals.insert(&"A".repeat(64)));
        assert!(approvals.insert(&"a".repeat(64)));
        assert!(!approvals.insert(&"a".repeat(64)));
        assert!(approvals.contains(&"a".repeat(64)));
        assert_eq!(approvals.len(), 1);
        assert!(approvals.remove(&"a".repeat(64)));
        assert!(approvals.is_empty());
    }

    #[test]
    fn line_of_counts_from_one() {
        assert_eq!(line_of("a\nb\nc", 0), 1);
        assert_eq!(line_of("a\nb\nc", 2), 2);
        assert_eq!(line_of("a\nb\nc", 4), 3);
    }
}
