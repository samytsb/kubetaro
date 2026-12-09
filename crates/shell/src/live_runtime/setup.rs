//! What the live host reads before its threads start, without any network access: the
//! kubeconfig files, the context to use, the installation key and the store partition
//! of the previous session (the first frame shows only the snapshot).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kd_api::codes::param;
use kd_api::connection::ConnectionFailure;
use kd_api::{Code, Params};
use kd_core::identity::{EnvFingerprint, InstallKey, context_tag, startup_partition_key};
use kd_core::kubeconfig::{
    AddedOutcome, AuthSummary, ConfirmationName, Kubeconfig, KubeconfigError, KubeconfigSources,
    confirmation_name, confirmation_target,
};
use kd_core::live::{AuthMethod, ContextSpec, HasCode, UnsupportedAuth};

use super::layout::StoreLayout;
use crate::contexts::{AuthKind, ContextEntry};
use crate::environment::resolve_env;
use crate::live::{AddedKubeconfig, AddedState, ContextList, LiveConfig};

/// The context the host connects to.
#[derive(Clone)]
pub(crate) struct Target {
    /// The context name.
    pub(crate) name: String,
    /// The resolved context (server, trust, credentials spec).
    pub(crate) spec: ContextSpec,
    /// Its file-name tag ([`context_tag`]), when the installation key is available.
    pub(crate) tag: Option<String>,
    /// The name to type to confirm a protected action.
    pub(crate) confirmation: ConfirmationName,
    /// The kubeconfig files read, in merge order (`KUBECONFIG` of exec).
    pub(crate) kubeconfig_files: Vec<PathBuf>,
}

/// The store opened at startup.
#[derive(Debug, Clone, Default)]
pub(crate) struct Startup {
    /// The fingerprint saved by the previous session.
    pub(crate) saved: Option<EnvFingerprint>,
    /// The store file of the latest sub-partition of the startup partition; `None`
    /// starts in memory (first session of the context).
    pub(crate) store: Option<PathBuf>,
}

/// Everything read before the threads start.
pub(crate) struct Prepared {
    /// The contexts of the picker.
    pub(crate) contexts: ContextList,
    /// The context to connect to, or why there is none.
    pub(crate) target: Result<Target, ConnectionFailure>,
    /// The installation key (partition keys and pseudonyms); `None` when its file
    /// cannot be read or written: the host then runs in memory only.
    pub(crate) key: Option<Arc<InstallKey>>,
    /// The store opened at startup.
    pub(crate) startup: Startup,
}

/// Reads everything the first frame needs.
pub(crate) fn prepare(config: &LiveConfig) -> Prepared {
    // The folders hold the key, the approvals and the store; a failure leaves the host
    // in memory only (the notice comes with the store).
    if let Err(error) = config.dirs.create_all() {
        tracing::warn!(error = %error.kind(), "app folders cannot be created");
    }
    let key = InstallKey::load_or_create(&config.dirs.install_key_file())
        .map_err(|error| {
            tracing::warn!(code = %error.code(), "installation key unavailable: memory only");
        })
        .ok()
        .map(Arc::new);
    let layout = StoreLayout::new(&config.dirs);
    let loaded = load(config);
    // The context the host opens: the one asked for, else the current context.
    let opened = loaded
        .as_ref()
        .ok()
        .and_then(|kubeconfig| wanted(config).or(kubeconfig.current_context().map(str::to_string)));
    let added = config.added_kubeconfig_files();
    let contexts = list(
        config,
        &loaded,
        &added,
        key.as_deref(),
        &layout,
        opened.as_deref(),
    );
    let target = match &loaded {
        Ok(kubeconfig) => resolve(kubeconfig, config.context.as_deref(), key.as_deref()),
        Err(failure) => Err(failure.clone()),
    };
    let startup = match (&target, &key) {
        (Ok(target), Some(key)) => startup(target, key, &layout),
        _ => Startup::default(),
    };
    Prepared {
        contexts,
        target,
        key,
        startup,
    }
}

/// The contexts of the picker, read again (`kd contexts`, the no-context start,
/// [`crate::live::read_contexts`]); `current` marks the `context` of `config` only.
/// Local files only: the kubeconfig files, the files they name (CA bundles), and the
/// cache folder for the "last opened" times. The installation key is read only if it
/// already exists, and nothing is written.
pub(crate) fn read_contexts(config: &LiveConfig) -> ContextList {
    contexts_of(config, &load(config), &config.added_kubeconfig_files())
}

/// What the launch rule reads ([`crate::launch::plan`]), with one read of the launch
/// sources only (**never the files opened in the app**: they never decide which context
/// opens): their context list, and whether they hold their `current-context` whole,
/// the context with the cluster and user entries it names. A listed `current-context`
/// whose cluster or user entry is missing fails at once as not in the kubeconfig
/// (`auth.context_not_found`): the launch never opens it. One that only a file opened
/// in the app defines is not listed (`CurrentGone`), one whose user entry only such a
/// file holds has an unknown auth (`CurrentUnsupported`).
pub(crate) fn read_launch_contexts(config: &LiveConfig) -> (ContextList, bool) {
    let loaded = load_sources(launch_sources(config));
    let current_whole = loaded.as_ref().is_ok_and(|kubeconfig| {
        kubeconfig.current_context().is_some_and(|current| {
            !matches!(
                kubeconfig.resolve(Some(current)),
                Err(KubeconfigError::ContextNotFound { .. })
            )
        })
    });
    (contexts_of(config, &loaded, &[]), current_whole)
}

/// [`read_contexts`] of the kubeconfig already read (`loaded`) with the files opened in
/// the app `added`.
fn contexts_of(
    config: &LiveConfig,
    loaded: &Result<Kubeconfig, ConnectionFailure>,
    added: &[PathBuf],
) -> ContextList {
    let key_file = config.dirs.install_key_file();
    let key = key_file
        .is_file()
        .then(|| InstallKey::load_or_create(&key_file).ok())
        .flatten();
    let layout = StoreLayout::new(&config.dirs);
    let opened = wanted(config);
    list(
        config,
        loaded,
        added,
        key.as_ref(),
        &layout,
        opened.as_deref(),
    )
}

/// The `context` of `config`, when it names one.
fn wanted(config: &LiveConfig) -> Option<String> {
    config.context.clone().filter(|name| !name.is_empty())
}

/// The launch sources of `config` ([`KubeconfigSources::resolve`]: the `--kubeconfig`
/// flags, else `KUBECONFIG`, else the default file, then the `extra_kubeconfigs` of the
/// settings), without the files opened in the app.
fn launch_sources(config: &LiveConfig) -> KubeconfigSources {
    KubeconfigSources::resolve(
        &config.kubeconfig_flags,
        config.kubeconfig_env.as_deref(),
        config.home.as_deref(),
        &config.settings.extra_kubeconfigs,
    )
}

/// The paths of the launch sources of `config`, absolute (lexically, as the loader
/// reads them): "Open a kubeconfig file…" refuses one of them.
pub(crate) fn launch_source_paths(config: &LiveConfig) -> Vec<PathBuf> {
    launch_sources(config)
        .files
        .iter()
        .map(|path| std::path::absolute(path).unwrap_or_else(|_| path.clone()))
        .collect()
}

/// Reads and merges the kubeconfig files of `config`: the launch sources, then the
/// files opened in the app ([`LiveConfig::added_kubeconfig_files`]), each on its own:
/// one that is missing or cannot be read is skipped and kept in
/// [`Kubeconfig::added`], and their `current-context` is never taken.
pub(crate) fn load(config: &LiveConfig) -> Result<Kubeconfig, ConnectionFailure> {
    let mut sources = launch_sources(config);
    sources.added = config.added_kubeconfig_files();
    load_sources(sources)
}

/// Reads and merges `sources`.
fn load_sources(sources: KubeconfigSources) -> Result<Kubeconfig, ConnectionFailure> {
    Kubeconfig::load(&sources).map_err(|error| failure_of(&error))
}

/// Reads `path` alone with the kubeconfig loader and its limits, for "Open a kubeconfig
/// file…" ([`crate::live::LiveConfig::add_kubeconfig_file`]): a missing file is
/// `auth.kubeconfig_not_found`, one that is too big, unreadable or not a kubeconfig is
/// `auth.kubeconfig_invalid` (a FIFO, a socket, a device or a folder too: only a
/// regular file is read), one without any context `auth.kubeconfig_no_contexts`. The
/// parameters name the path (and a location), never the text. Nothing else is read: no
/// credential, no exec plugin, no network. Returns the names of its contexts.
pub(crate) fn check_kubeconfig_file(path: &Path) -> Result<Vec<String>, ConnectionFailure> {
    // A folder would stand for its files: an opened file is a file.
    if std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(failure_of(&KubeconfigError::Unreadable {
            path: path.to_path_buf(),
        }));
    }
    let sources = KubeconfigSources {
        files: vec![path.to_path_buf()],
        required: vec![path.to_path_buf()],
        ..KubeconfigSources::default()
    };
    let kubeconfig = Kubeconfig::load(&sources).map_err(|error| failure_of(&error))?;
    if kubeconfig.contexts().is_empty() {
        let params = Params::from([(param::PATH.to_string(), path.display().to_string())]);
        return Err(ConnectionFailure::new(
            Code::AuthKubeconfigNoContexts,
            params,
        ));
    }
    Ok(kubeconfig
        .contexts()
        .iter()
        .map(|entry| entry.name.clone())
        .collect())
}

/// Refuses the file `path` opened in the app when every context it holds (`names`) is
/// already in the list of `config`: the first file of a name wins, so it would add no
/// row (`auth.kubeconfig_no_new_contexts`, with the path). A list that cannot be read
/// lists nothing: the file is then taken.
pub(crate) fn check_new_contexts(
    config: &LiveConfig,
    path: &Path,
    names: &[String],
) -> Result<(), ConnectionFailure> {
    let listed: std::collections::BTreeSet<String> = match load(config) {
        Ok(kubeconfig) => kubeconfig
            .contexts()
            .iter()
            .map(|entry| entry.name.clone())
            .collect(),
        Err(_) => return Ok(()),
    };
    if names.iter().all(|name| listed.contains(name)) {
        let params = Params::from([(param::PATH.to_string(), path.display().to_string())]);
        return Err(ConnectionFailure::new(
            Code::AuthKubeconfigNoNewContexts,
            params,
        ));
    }
    Ok(())
}

/// Resolves the context named `wanted` (or the current one).
pub(crate) fn resolve(
    kubeconfig: &Kubeconfig,
    wanted: Option<&str>,
    key: Option<&InstallKey>,
) -> Result<Target, ConnectionFailure> {
    let spec = kubeconfig
        .resolve(wanted)
        .map_err(|error| failure_of(&error))?;
    let name = spec.context_name.clone();
    let all = kubeconfig.contexts();
    let confirmation = match all.iter().find(|entry| entry.name == name) {
        Some(entry) => confirmation_target(entry, all),
        // Not listed (cannot happen for a resolved context): the full name is typed.
        None => ConfirmationName {
            context: name.clone(),
            short: name.clone(),
            expected: name.clone(),
            ambiguous: true,
        },
    };
    Ok(Target {
        tag: key.map(|key| context_tag(key, &name)),
        name,
        spec,
        confirmation,
        kubeconfig_files: kubeconfig.files().to_vec(),
    })
}

/// The partition and store to open at startup for `target`.
fn startup(target: &Target, key: &InstallKey, layout: &StoreLayout) -> Startup {
    let saved = target
        .tag
        .as_deref()
        .and_then(|tag| layout.saved_fingerprint(tag));
    let partition = match startup_partition_key(key, &target.spec, saved.as_ref()) {
        Ok(partition) => partition,
        Err(error) => {
            tracing::warn!(code = %error.code(), "no startup partition");
            None
        }
    };
    let store = partition
        .as_ref()
        .and_then(|partition| layout.startup_store(partition))
        .map(|(_, store)| store);
    Startup { saved, store }
}

/// The context list of `loaded`: `current` marks `opened`, `kubeconfig_current` the
/// `current-context` (on a row of a launch source only), each environment comes from
/// the overrides of the preferences of `config`, else the guess, and `added` says what
/// became of each file opened in the app (`added`, the files `loaded` was read with).
fn list(
    config: &LiveConfig,
    loaded: &Result<Kubeconfig, ConnectionFailure>,
    added: &[PathBuf],
    key: Option<&InstallKey>,
    layout: &StoreLayout,
    opened: Option<&str>,
) -> ContextList {
    let kubeconfig = match loaded {
        Ok(kubeconfig) => kubeconfig,
        Err(failure) => {
            // The list cannot be read: each opened file is checked alone, so that the
            // picker still says which one has a problem of its own.
            let added = added
                .iter()
                .map(|path| AddedKubeconfig {
                    path: path.clone(),
                    state: match check_kubeconfig_file(path) {
                        Err(failure) => AddedState::Failed {
                            code: failure.code,
                            params: failure.params,
                        },
                        Ok(_) => AddedState::NotRead,
                    },
                })
                .collect();
            return ContextList {
                error: Some((failure.code, failure.params.clone())),
                added,
                ..ContextList::default()
            };
        }
    };
    let added = added_states(kubeconfig);
    // The rows a file opened in the app adds: never the `current-context` chip.
    let from_opened: std::collections::BTreeSet<&str> = added
        .iter()
        .flat_map(|file| match &file.state {
            AddedState::Read { contexts } => contexts.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        })
        .collect();
    let overrides = config
        .preferences
        .as_ref()
        .map(|preferences| preferences.current().environments)
        .unwrap_or_default();
    let all = kubeconfig.contexts();
    let contexts = all
        .iter()
        .map(|entry| {
            let auth = kubeconfig
                .auth_summary(Some(&entry.name))
                .map(|summary| auth_kind(&summary))
                .unwrap_or(AuthKind::Unsupported {
                    name: String::from("unknown"),
                });
            let server = entry
                .server
                .as_deref()
                .map(host_and_port)
                .unwrap_or_default();
            let (env, env_guessed) = resolve_env(&entry.name, &server, &overrides);
            ContextEntry {
                name: entry.name.clone(),
                server,
                auth,
                namespace: entry.namespace.clone(),
                cached_at: key.and_then(|key| cached_at(kubeconfig, &entry.name, key, layout)),
                current: Some(entry.name.as_str()) == opened,
                kubeconfig_current: Some(entry.name.as_str()) == kubeconfig.current_context()
                    && !from_opened.contains(entry.name.as_str()),
                env,
                env_guessed,
                short_name: confirmation_name(entry, all),
            }
        })
        .collect();
    ContextList {
        files: kubeconfig.files().to_vec(),
        current: kubeconfig.current_context().map(str::to_string),
        contexts,
        error: None,
        added,
    }
}

/// What became of each file opened in the app at the read of `kubeconfig`: the
/// contexts a read file adds are the ones first defined in it.
fn added_states(kubeconfig: &Kubeconfig) -> Vec<AddedKubeconfig> {
    kubeconfig
        .added()
        .iter()
        .map(|file| {
            let state = match &file.outcome {
                AddedOutcome::Read => {
                    let absolute =
                        std::path::absolute(&file.path).unwrap_or_else(|_| file.path.clone());
                    AddedState::Read {
                        contexts: kubeconfig
                            .contexts()
                            .iter()
                            .filter(|entry| entry.defined_in == absolute)
                            .map(|entry| entry.name.clone())
                            .collect(),
                    }
                }
                AddedOutcome::AlreadyRead => AddedState::AlreadyRead,
                AddedOutcome::Skipped(error) => AddedState::Failed {
                    code: error.code(),
                    params: error.params(),
                },
            };
            AddedKubeconfig {
                path: file.path.clone(),
                state,
            }
        })
        .collect()
}

/// When the context `name` was last opened in this app, if it has a cache: the time of
/// its own last session ([`StoreLayout::opened_at`]), not the time of the shared store,
/// which another context on the same cluster and user also writes.
fn cached_at(
    kubeconfig: &Kubeconfig,
    name: &str,
    key: &InstallKey,
    layout: &StoreLayout,
) -> Option<kd_api::UnixMillis> {
    let spec = kubeconfig.resolve(Some(name)).ok()?;
    let tag = context_tag(key, name);
    let saved = layout.saved_fingerprint(&tag)?;
    let partition = startup_partition_key(key, &spec, Some(&saved)).ok()??;
    let written = layout.cached_at(&partition)?;
    Some(layout.opened_at(&tag).unwrap_or(written))
}

/// The picker label of an auth summary.
fn auth_kind(summary: &AuthSummary) -> AuthKind {
    match summary.method {
        AuthMethod::Exec => AuthKind::Exec {
            plugin: summary.plugin.clone().unwrap_or_default(),
        },
        AuthMethod::Token | AuthMethod::TokenFile => AuthKind::Token,
        AuthMethod::ClientCertificate => AuthKind::ClientCertificate,
        AuthMethod::Anonymous => AuthKind::Anonymous,
        AuthMethod::Unsupported => match &summary.unsupported {
            Some(UnsupportedAuth::AuthProvider { name }) if name == "oidc" => AuthKind::Oidc,
            Some(UnsupportedAuth::AuthProvider { name }) => {
                AuthKind::Unsupported { name: name.clone() }
            }
            Some(UnsupportedAuth::BasicAuth) => AuthKind::Unsupported {
                name: String::from("basic-auth"),
            },
            Some(UnsupportedAuth::Impersonation) => AuthKind::Unsupported {
                name: String::from("impersonation"),
            },
            None => AuthKind::Unsupported {
                name: String::from("unknown"),
            },
        },
    }
}

/// `host:port` of a server URL (`https://k8s.test:6443/prefix` gives `k8s.test:6443`).
fn host_and_port(server: &str) -> String {
    let without_scheme = server.split_once("://").map_or(server, |(_, rest)| rest);
    without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The connection failure of an error with a code.
pub(crate) fn failure_of(error: &impl HasCode) -> ConnectionFailure {
    ConnectionFailure::new(error.code(), error.params())
}

/// A failure with only a code.
pub(crate) fn failure_code(code: Code) -> ConnectionFailure {
    ConnectionFailure::new(code, Params::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picker_shows_host_and_port() {
        assert_eq!(host_and_port("https://k8s.test:6443"), "k8s.test:6443");
        assert_eq!(
            host_and_port("https://rancher.test/k8s/clusters/c-1"),
            "rancher.test"
        );
        assert_eq!(host_and_port("k8s.test:443"), "k8s.test:443");
    }
}
