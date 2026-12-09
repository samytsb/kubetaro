//! Kubeconfig loading, merging and context resolution.
//!
//! # Rules (kubectl compatible)
//!
//! - **Sources** ([`KubeconfigSources::resolve`]): the `--kubeconfig` flags when given
//!   (repeatable), else the `KUBECONFIG` list (split with `:` on Unix, `;` on Windows,
//!   empty entries and duplicates dropped), else `<home>/.kube/config`; then the extra
//!   files of the settings. Pure function: it never reads the process environment, so
//!   tests pass fixture paths and never touch a real kubeconfig.
//! - **Added files** ([`KubeconfigSources::added`]): the files opened in the app ("Open
//!   a kubeconfig file…", remembered from one launch to the next by the shell), read
//!   after every other file, each on its own. One that is missing, is not a regular
//!   file, cannot be read, is too big, is not YAML or uses a name twice is skipped and
//!   its error kept in [`Kubeconfig::added`]: it never makes the load fail. A folder
//!   is refused without being listed. Its names
//!   merge like any file's (the first file that defines a name wins, so it never
//!   shadows an earlier file), but **its `current-context` is never taken**: the
//!   current context comes from the other files only. A path already read (the same
//!   absolute path as an earlier file) is not read twice ([`AddedOutcome::AlreadyRead`]).
//! - **Merge** ([`Kubeconfig::load`]): files are read in order; for `clusters`,
//!   `users` and `contexts`, the first file that defines a name wins; `current-context`
//!   comes from the first file that sets it. A missing file of a `KUBECONFIG` list (or
//!   of the extra files) is skipped; a missing `--kubeconfig` file is an error, like
//!   kubectl; no readable file at all is [`KubeconfigError::NotFound`]. Each file is
//!   parsed like kubectl does: a key written twice keeps its last value, only the first
//!   YAML document is read, an empty or `null` document is an empty config.
//! - **Paths**: relative `certificate-authority`, `client-certificate`, `client-key`,
//!   `tokenFile` and exec `command` paths (a command with a path separator) are resolved
//!   against the directory of the file that defined the entry. A directory in the list
//!   (an extra directory of the settings) stands for its non-hidden files, by name; a
//!   file of a directory that cannot be read or parsed is skipped and reported by
//!   [`Kubeconfig::skipped`], so a stray file never blocks the other kubeconfigs.
//! - **Resolution** ([`Kubeconfig::resolve`]) gives a [`ContextSpec`]: base64 data
//!   decoded, the CA file read into [`crate::live::CaBundle`] (a CA together with
//!   `insecure-skip-tls-verify` is refused, like kubectl), token and certificate files
//!   left as paths (read by the `auth` module), `proxy-url` and `tls-server-name` kept.
//!   A server URL with user information is refused.
//! - **Secrets**: `token`, `client-key-data`, `client-certificate-data`, exec `args` and
//!   `env` values go straight into `SecretString`; `password` is skipped without being
//!   allocated (`serde::de::IgnoredAny`). Errors carry a path and a location
//!   (`users[2].user.exec`), never the YAML text: serde-saphyr error messages can quote
//!   the input, so only their location is kept.
//! - **Unsupported methods** become [`crate::live::UnsupportedAuth`], refused by the
//!   `auth` module before any request: `auth-provider` (oidc points to kubelogin),
//!   impersonation (`as`, `as-groups`, ...; refused rather than silently ignored,
//!   [`UnsupportedAuth::Impersonation`]) and basic auth when no other method is set.
//! - **Proxies**: `proxy-url` is kept on [`crate::live::ClusterTarget`]. `HTTPS_PROXY`
//!   and `NO_PROXY` come from the resolved environment
//!   ([`crate::live::ResolvedEnv::proxy_env`]), never from the process, and are applied
//!   by the transport; `proxy-url` wins over them.
//! - The kubeconfig is never written. Parsing uses serde-saphyr.
//!
//! # Tests
//!
//! Fixture kubeconfigs live in `crates/core/tests/fixtures/kubeconfig/` (fake servers
//! such as `https://k8s.test:6443`, fake tokens like `witness-token`); tests are
//! named `kubeconfig_*.rs`.

pub(crate) mod files;
mod raw;
mod resolve;
mod short_name;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use kd_api::codes::param;
use kd_api::{Code, Params};
use thiserror::Error;

use self::files::{SourceEntry, expand, look, read_capped};
use self::raw::{RawCluster, RawFile, RawUser};
use self::resolve::{Defined, auth_spec, cluster_target, server_for_picker};
pub use self::short_name::{
    ConfirmationName, confirmation_matches, confirmation_name, confirmation_target,
    short_cluster_name,
};
use crate::live::{AuthMethod, AuthSpec, ContextSpec, HasCode, UnsupportedAuth, params_of};

/// The ordered list of kubeconfig files to read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KubeconfigSources {
    /// The files, in merge order (first wins).
    pub files: Vec<PathBuf>,
    /// The files that must exist: the `--kubeconfig` flags. A missing one is
    /// [`KubeconfigError::NotFound`] instead of a silent skip, so that a mistyped flag
    /// never falls back to the context of another file.
    pub required: Vec<PathBuf>,
    /// The files opened in the app, read after [`KubeconfigSources::files`], each on its
    /// own: a failure is kept in [`Kubeconfig::added`], never returned, and their
    /// `current-context` is never taken (see the module rules).
    /// [`KubeconfigSources::resolve`] leaves it empty; the shell fills it.
    pub added: Vec<PathBuf>,
}

impl KubeconfigSources {
    /// A list of files that may all be missing (like a `KUBECONFIG` list).
    pub fn from_files(files: Vec<PathBuf>) -> Self {
        KubeconfigSources {
            files,
            ..KubeconfigSources::default()
        }
    }

    /// Builds the list from the `--kubeconfig` flags, the raw `KUBECONFIG` value, the
    /// home directory and the extra files of the settings (see the module rules).
    ///
    /// The flags replace `KUBECONFIG`, which replaces `<home>/.kube/config` (an empty
    /// `KUBECONFIG` counts as absent); the extra files come last. Empty entries and
    /// duplicates are dropped, the first occurrence is kept. The flags are
    /// [`KubeconfigSources::required`]. Nothing is read from the disk or the process
    /// environment.
    pub fn resolve(
        flags: &[PathBuf],
        kubeconfig_env: Option<&OsStr>,
        home: Option<&Path>,
        extra: &[PathBuf],
    ) -> Self {
        let from_env: Vec<PathBuf> = kubeconfig_env
            .map(|value| std::env::split_paths(value).collect())
            .unwrap_or_default();
        let has_env = from_env.iter().any(|path| !path.as_os_str().is_empty());
        let main: Vec<PathBuf> = if !flags.is_empty() {
            flags.to_vec()
        } else if has_env {
            from_env
        } else {
            home.map(|home| vec![home.join(".kube").join("config")])
                .unwrap_or_default()
        };
        let mut files: Vec<PathBuf> = Vec::new();
        for path in main.into_iter().chain(extra.iter().cloned()) {
            if !path.as_os_str().is_empty() && !files.contains(&path) {
                files.push(path);
            }
        }
        let required = flags
            .iter()
            .filter(|path| !path.as_os_str().is_empty())
            .cloned()
            .collect();
        KubeconfigSources {
            files,
            required,
            added: Vec::new(),
        }
    }
}

/// What became of one file opened in the app ([`KubeconfigSources::added`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedFile {
    /// The path, as given in [`KubeconfigSources::added`].
    pub path: PathBuf,
    /// Read, already read, or skipped with its error.
    pub outcome: AddedOutcome,
}

/// The outcome of one file opened in the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddedOutcome {
    /// Read and merged: the contexts it adds are the [`Kubeconfig::contexts`] whose
    /// [`ContextEntry::defined_in`] is its absolute path (none when every name it holds
    /// was defined before, or when it is empty).
    Read,
    /// The same absolute path was read before (a launch source, a file of a folder of
    /// the settings, or the same file opened twice): read once, there.
    AlreadyRead,
    /// Not read: missing ([`KubeconfigError::NotFound`]), a folder, not a regular file
    /// or unreadable ([`KubeconfigError::Unreadable`]), too big or not a kubeconfig
    /// ([`KubeconfigError::Invalid`]). Nothing of it was merged.
    Skipped(KubeconfigError),
}

/// One context of the merged kubeconfig, for the context picker (screen 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextEntry {
    /// Context name.
    pub name: String,
    /// Cluster entry name.
    pub cluster: String,
    /// User entry name.
    pub user: String,
    /// Default namespace.
    pub namespace: Option<String>,
    /// Server URL of the cluster entry, when it exists (shown in mono in the picker).
    /// Never holds user information: such a URL is reduced to its scheme, host and port.
    pub server: Option<String>,
    /// The file that defined the context.
    pub defined_in: PathBuf,
}

impl ContextEntry {
    /// The host of [`ContextEntry::server`] (for example `k8s.test`), if any.
    pub fn server_host(&self) -> Option<String> {
        let uri: http::Uri = self.server.as_deref()?.parse().ok()?;
        uri.host()
            .filter(|host| !host.is_empty())
            .map(str::to_string)
    }
}

/// The authentication of a context, for the picker and the diagnostic report ("type
/// d'auth" and plugin name). Holds no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSummary {
    /// The main method ([`AuthSpec::method`]).
    pub method: AuthMethod,
    /// The exec plugin name (`aws`, `gke-gcloud-auth-plugin`), for [`AuthMethod::Exec`].
    pub plugin: Option<String>,
    /// The unsupported method, for [`AuthMethod::Unsupported`].
    pub unsupported: Option<UnsupportedAuth>,
}

impl AuthSummary {
    /// Summarizes a resolved [`AuthSpec`].
    pub fn of(spec: &AuthSpec) -> Self {
        AuthSummary {
            method: spec.method(),
            plugin: spec.exec.as_ref().map(|exec| exec.plugin_name()),
            unsupported: spec.unsupported.clone(),
        }
    }

    /// A short English label: `exec: aws`, `token`, `token file`, `client certificate`,
    /// `anonymous`, `oidc (unsupported)`, `basic auth (unsupported)`.
    pub fn label(&self) -> String {
        match self.method {
            AuthMethod::Anonymous => String::from("anonymous"),
            AuthMethod::Token => String::from("token"),
            AuthMethod::TokenFile => String::from("token file"),
            AuthMethod::ClientCertificate => String::from("client certificate"),
            AuthMethod::Exec => match &self.plugin {
                Some(plugin) => format!("exec: {plugin}"),
                None => String::from("exec"),
            },
            AuthMethod::Unsupported => match &self.unsupported {
                Some(UnsupportedAuth::AuthProvider { name }) => format!("{name} (unsupported)"),
                Some(UnsupportedAuth::BasicAuth) => String::from("basic auth (unsupported)"),
                Some(UnsupportedAuth::Impersonation) => String::from("impersonation (unsupported)"),
                None => String::from("unsupported"),
            },
        }
    }
}

/// The merged kubeconfig: names and references only until a context is resolved.
///
/// Its `Debug` form lists the files, the skipped files, the files opened in the app, the
/// current context and the context entries only:
/// the raw cluster and user entries (tokens, keys, server URLs that may hold user
/// information) are never printed.
#[derive(Clone)]
pub struct Kubeconfig {
    files: Vec<PathBuf>,
    current_context: Option<String>,
    contexts: Vec<ContextEntry>,
    clusters: BTreeMap<String, Defined<RawCluster>>,
    users: BTreeMap<String, Defined<RawUser>>,
    skipped: Vec<KubeconfigError>,
    added: Vec<AddedFile>,
}

impl fmt::Debug for Kubeconfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Kubeconfig")
            .field("files", &self.files)
            .field("skipped", &self.skipped)
            .field("added", &self.added)
            .field("current_context", &self.current_context)
            .field("contexts", &self.contexts)
            .field("clusters", &self.clusters.len())
            .field("users", &self.users.len())
            .finish()
    }
}

/// A context of one file, before the server URL of its cluster is known.
struct PendingContext {
    name: String,
    cluster: String,
    user: String,
    namespace: Option<String>,
    defined_in: PathBuf,
}

/// The state of a merge in progress.
#[derive(Default)]
struct Merge {
    files: Vec<PathBuf>,
    current_context: Option<String>,
    contexts: Vec<PendingContext>,
    clusters: BTreeMap<String, Defined<RawCluster>>,
    users: BTreeMap<String, Defined<RawUser>>,
    skipped: Vec<KubeconfigError>,
    added: Vec<AddedFile>,
}

impl Merge {
    /// Whether `file` (an absolute path) was read already.
    fn has_read(&self, file: &Path) -> bool {
        self.files.iter().any(|read| read == file)
    }

    /// Reads, parses and adds one file. A file already read is ignored. Nothing is added
    /// when the file fails, so a failed file of a directory can be skipped.
    fn read_file(&mut self, file: &Path) -> Result<(), KubeconfigError> {
        if self.has_read(file) {
            return Ok(());
        }
        let parsed = parse_file(file)?;
        self.add(file, parsed, true);
        tracing::debug!(file = %file.display(), "kubeconfig file read");
        Ok(())
    }

    /// Reads one file opened in the app (`path` as given, see
    /// [`KubeconfigSources::added`]): its outcome is recorded, never returned, and its
    /// `current-context` is never taken. Only a regular file is read; a folder is
    /// refused without being listed ([`look`]).
    fn read_added_file(&mut self, path: &Path) {
        let outcome = match look(path) {
            Ok(None) => AddedOutcome::Skipped(KubeconfigError::NotFound {
                tried: vec![path.to_path_buf()],
            }),
            Ok(Some((file, metadata))) if !metadata.is_dir() => {
                if self.has_read(&file) {
                    AddedOutcome::AlreadyRead
                } else {
                    match parse_file(&file) {
                        Ok(parsed) => {
                            self.add(&file, parsed, false);
                            AddedOutcome::Read
                        }
                        Err(error) => AddedOutcome::Skipped(error),
                    }
                }
            }
            // A folder (or a path that cannot be looked at): never listed.
            Err(_) | Ok(Some(_)) => AddedOutcome::Skipped(KubeconfigError::Unreadable {
                path: path.to_path_buf(),
            }),
        };
        match &outcome {
            AddedOutcome::Skipped(error) => tracing::debug!(
                file = %path.display(),
                code = error.code().as_str(),
                "kubeconfig file opened in the app cannot be used, skipped"
            ),
            AddedOutcome::Read => {
                tracing::debug!(file = %path.display(), "kubeconfig file opened in the app read");
            }
            AddedOutcome::AlreadyRead => tracing::debug!(
                file = %path.display(),
                "kubeconfig file opened in the app already read"
            ),
        }
        self.added.push(AddedFile {
            path: path.to_path_buf(),
            outcome,
        });
    }

    /// Reads a file found in a directory: a failure is recorded in `skipped` and
    /// logged, never fatal.
    fn read_directory_file(&mut self, file: &Path) {
        if let Err(error) = self.read_file(file) {
            tracing::warn!(
                file = %file.display(),
                code = error.code().as_str(),
                "kubeconfig file of a directory cannot be used, skipped"
            );
            if !self.skipped.contains(&error) {
                self.skipped.push(error);
            }
        }
    }

    /// Adds one parsed file whose names were checked: for each name the first file wins.
    /// `may_set_current`: its `current-context` is taken when no earlier file set one
    /// (never for a file opened in the app).
    fn add(&mut self, file: &Path, raw: RawFile, may_set_current: bool) {
        if may_set_current && self.current_context.is_none() {
            self.current_context = raw
                .current_context
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty());
        }

        for (index, item) in raw.clusters.into_iter().flatten().enumerate() {
            let Some(name) = entry_name(file, "clusters", index, item.name.as_deref()) else {
                continue;
            };
            self.clusters.entry(name).or_insert_with(|| Defined {
                value: item.cluster.unwrap_or_default(),
                file: file.to_path_buf(),
                index,
            });
        }

        for (index, item) in raw.users.into_iter().flatten().enumerate() {
            let Some(name) = entry_name(file, "users", index, item.name.as_deref()) else {
                continue;
            };
            self.users.entry(name).or_insert_with(|| Defined {
                value: item.user.unwrap_or_default(),
                file: file.to_path_buf(),
                index,
            });
        }

        for (index, item) in raw.contexts.into_iter().flatten().enumerate() {
            let Some(name) = entry_name(file, "contexts", index, item.name.as_deref()) else {
                continue;
            };
            if self.contexts.iter().any(|context| context.name == name) {
                continue;
            }
            let context = item.context.unwrap_or_default();
            let text = |value: Option<String>| {
                value
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            };
            self.contexts.push(PendingContext {
                name,
                cluster: text(context.cluster).unwrap_or_default(),
                user: text(context.user).unwrap_or_default(),
                namespace: text(context.namespace),
                defined_in: file.to_path_buf(),
            });
        }

        self.files.push(file.to_path_buf());
    }

    /// The merged kubeconfig, with the server URL of each context.
    fn finish(self) -> Kubeconfig {
        let contexts = self
            .contexts
            .into_iter()
            .map(|context| {
                let server = self
                    .clusters
                    .get(&context.cluster)
                    .and_then(|cluster| server_for_picker(cluster.value.server.as_deref()));
                ContextEntry {
                    name: context.name,
                    cluster: context.cluster,
                    user: context.user,
                    namespace: context.namespace,
                    server,
                    defined_in: context.defined_in,
                }
            })
            .collect();
        Kubeconfig {
            files: self.files,
            current_context: self.current_context,
            contexts,
            clusters: self.clusters,
            users: self.users,
            skipped: self.skipped,
            added: self.added,
        }
    }
}

/// Reads and parses one file (an absolute path), checking that no list uses a name
/// twice. Only a regular file of at most 16 MiB is read (`read_capped`).
fn parse_file(file: &Path) -> Result<RawFile, KubeconfigError> {
    let bytes = read_capped(file).map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidData {
            KubeconfigError::Invalid {
                path: file.to_path_buf(),
                location: None,
            }
        } else {
            KubeconfigError::Unreadable {
                path: file.to_path_buf(),
            }
        }
    })?;
    let parsed = raw::parse(&bytes).map_err(|location| KubeconfigError::Invalid {
        path: file.to_path_buf(),
        location,
    })?;
    check_unique_names(file, &parsed)?;
    Ok(parsed)
}

/// The trimmed name of item `index` of `list`, or `None` (the item is skipped) when it
/// has no name.
fn entry_name(file: &Path, list: &str, index: usize, name: Option<&str>) -> Option<String> {
    let name = name.map(str::trim).filter(|name| !name.is_empty());
    if name.is_none() {
        tracing::debug!(file = %file.display(), list, index, "kubeconfig entry without a name skipped");
    }
    name.map(str::to_string)
}

/// Checks that no list of `raw` uses a name twice: such a file is invalid, like kubectl.
fn check_unique_names(file: &Path, raw: &RawFile) -> Result<(), KubeconfigError> {
    let lists = [
        (
            "clusters",
            names(&raw.clusters, |item| item.name.as_deref()),
        ),
        ("users", names(&raw.users, |item| item.name.as_deref())),
        (
            "contexts",
            names(&raw.contexts, |item| item.name.as_deref()),
        ),
    ];
    for (list, names) in lists {
        let mut seen = BTreeSet::new();
        for (index, name) in names.into_iter().enumerate() {
            let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
                continue;
            };
            if !seen.insert(name) {
                return Err(KubeconfigError::Invalid {
                    path: file.to_path_buf(),
                    location: Some(format!("{list}[{index}].name")),
                });
            }
        }
    }
    Ok(())
}

/// The names of the items of one list, in order (`None` for an item without a name).
fn names<T>(items: &Option<Vec<T>>, name: impl Fn(&T) -> Option<&str>) -> Vec<Option<&str>> {
    items.iter().flatten().map(name).collect()
}

impl Kubeconfig {
    /// Reads and merges `sources`.
    ///
    /// Missing files are skipped, except the [`KubeconfigSources::required`] ones
    /// ([`KubeconfigError::NotFound`]). A file of the list that exists but cannot be read
    /// or parsed is an error (kubectl fails the same way). A file found in a directory of
    /// the list is skipped when it fails, and its error kept in [`Kubeconfig::skipped`].
    /// A file listed twice (also through a directory) is read once. The files opened in
    /// the app ([`KubeconfigSources::added`]) come last and never make the load fail
    /// ([`Kubeconfig::added`]); when only they can be read, the load succeeds with
    /// their contexts. Nothing read at all is [`KubeconfigError::NotFound`] with the
    /// paths of [`KubeconfigSources::files`].
    pub fn load(sources: &KubeconfigSources) -> Result<Kubeconfig, KubeconfigError> {
        let mut merge = Merge::default();
        for source in &sources.files {
            let entry = expand(source).map_err(|_| KubeconfigError::Unreadable {
                path: source.clone(),
            })?;
            match entry {
                SourceEntry::Missing if sources.required.contains(source) => {
                    return Err(KubeconfigError::NotFound {
                        tried: vec![source.clone()],
                    });
                }
                SourceEntry::Missing => {
                    tracing::debug!(file = %source.display(), "kubeconfig file not found, skipped");
                }
                SourceEntry::File(file) => merge.read_file(&file)?,
                SourceEntry::Directory(files) => {
                    for file in files {
                        merge.read_directory_file(&file);
                    }
                }
            }
        }
        for path in &sources.added {
            merge.read_added_file(path);
        }
        if merge.files.is_empty() {
            return Err(KubeconfigError::NotFound {
                tried: sources.files.clone(),
            });
        }
        Ok(merge.finish())
    }

    /// The files actually read, in order, the files opened in the app that were read
    /// last (the `KUBECONFIG` list given to exec plugins).
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// The files of a directory of the list that were skipped because they cannot be
    /// read or parsed, with the reason (for a notice in the UI). Empty most of the time.
    pub fn skipped(&self) -> &[KubeconfigError] {
        &self.skipped
    }

    /// The files opened in the app ([`KubeconfigSources::added`]), in their order, each
    /// with what became of it.
    pub fn added(&self) -> &[AddedFile] {
        &self.added
    }

    /// `current-context`, if a file of [`KubeconfigSources::files`] sets it (never a
    /// file opened in the app).
    pub fn current_context(&self) -> Option<&str> {
        self.current_context.as_deref()
    }

    /// Every context, in merge order.
    pub fn contexts(&self) -> &[ContextEntry] {
        &self.contexts
    }

    /// Resolves `context` (or the current context when `None`; `--context` wins).
    pub fn resolve(&self, context: Option<&str>) -> Result<ContextSpec, KubeconfigError> {
        let entry = self.entry(context)?;
        let not_found = || KubeconfigError::ContextNotFound {
            context: entry.name.clone(),
        };
        let cluster = self.clusters.get(&entry.cluster).ok_or_else(not_found)?;
        let user = self.users.get(&entry.user).ok_or_else(not_found)?;
        Ok(ContextSpec {
            context_name: entry.name.clone(),
            cluster_name: entry.cluster.clone(),
            user_name: entry.user.clone(),
            namespace: entry.namespace.clone(),
            target: cluster_target(&entry.name, cluster)?,
            auth: auth_spec(user)?,
            user_file: user.file.clone(),
            kubeconfig_files: self.files.clone(),
        })
    }

    /// The authentication of `context` (or of the current context when `None`), without
    /// resolving the cluster: for the picker and the diagnostic report.
    pub fn auth_summary(&self, context: Option<&str>) -> Result<AuthSummary, KubeconfigError> {
        let entry = self.entry(context)?;
        let user = self
            .users
            .get(&entry.user)
            .ok_or_else(|| KubeconfigError::ContextNotFound {
                context: entry.name.clone(),
            })?;
        Ok(AuthSummary::of(&auth_spec(user)?))
    }

    /// The entry of `context`, or of the current context.
    fn entry(&self, context: Option<&str>) -> Result<&ContextEntry, KubeconfigError> {
        let name = context
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or(self.current_context.as_deref())
            .ok_or_else(|| KubeconfigError::NoContext {
                path: self.files.first().cloned(),
            })?;
        self.contexts
            .iter()
            .find(|entry| entry.name == name)
            .ok_or_else(|| KubeconfigError::ContextNotFound {
                context: name.to_string(),
            })
    }
}

/// Why a kubeconfig cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KubeconfigError {
    /// No file of the list exists (`auth.kubeconfig_not_found`).
    #[error("no kubeconfig file found")]
    NotFound {
        /// Every path tried, in order.
        tried: Vec<PathBuf>,
    },
    /// A file exists but cannot be read (`auth.kubeconfig_invalid`).
    #[error("kubeconfig {path} cannot be read")]
    Unreadable {
        /// The file.
        path: PathBuf,
    },
    /// A file is not a valid kubeconfig (`auth.kubeconfig_invalid`).
    #[error("kubeconfig {path} is invalid")]
    Invalid {
        /// The file.
        path: PathBuf,
        /// Where, as a path like `users[2].user.exec` (never the YAML text).
        location: Option<String>,
    },
    /// A file named by the kubeconfig (CA file) cannot be read (`auth.kubeconfig_invalid`).
    #[error("file {path} named by the kubeconfig cannot be read")]
    ReferencedFileUnreadable {
        /// The referenced file.
        path: PathBuf,
    },
    /// No context chosen and no `current-context` (`auth.no_context`).
    #[error("no current context")]
    NoContext {
        /// The first file of the list.
        path: Option<PathBuf>,
    },
    /// The context, or the cluster or user it names, is missing (`auth.context_not_found`).
    #[error("context {context} not found or incomplete")]
    ContextNotFound {
        /// The context name.
        context: String,
    },
    /// The server URL is missing, not http(s), or holds user information
    /// (`auth.kubeconfig_invalid`).
    #[error("invalid server URL for context {context}")]
    InvalidServer {
        /// The context name.
        context: String,
        /// The file of the cluster entry.
        path: PathBuf,
    },
}

impl HasCode for KubeconfigError {
    fn code(&self) -> Code {
        match self {
            KubeconfigError::NotFound { .. } => Code::AuthKubeconfigNotFound,
            KubeconfigError::Unreadable { .. }
            | KubeconfigError::Invalid { .. }
            | KubeconfigError::ReferencedFileUnreadable { .. }
            | KubeconfigError::InvalidServer { .. } => Code::AuthKubeconfigInvalid,
            KubeconfigError::NoContext { .. } => Code::AuthNoContext,
            KubeconfigError::ContextNotFound { .. } => Code::AuthContextNotFound,
        }
    }

    fn params(&self) -> Params {
        let display = |path: &Path| Some(path.display().to_string());
        match self {
            KubeconfigError::NotFound { tried } => {
                params_of([(param::PATH, tried.first().and_then(|path| display(path)))])
            }
            KubeconfigError::Unreadable { path }
            | KubeconfigError::ReferencedFileUnreadable { path }
            | KubeconfigError::InvalidServer { path, .. } => {
                params_of([(param::PATH, display(path))])
            }
            KubeconfigError::Invalid { path, location } => params_of([
                (param::PATH, display(path)),
                (param::JSON_PATH, location.clone()),
            ]),
            KubeconfigError::NoContext { path } => {
                params_of([(param::PATH, path.as_deref().and_then(display))])
            }
            KubeconfigError::ContextNotFound { context } => {
                params_of([(param::CONTEXT, Some(context.clone()))])
            }
        }
    }
}
