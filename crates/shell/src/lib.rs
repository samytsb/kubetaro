//! The hosts of Kubetaro: they run the kd-core engine on its own
//! thread and hand the UI kd-api types only: the UI sees no Kubernetes type and no kd-core
//! type.
//!
//! - [`LiveHost`] (v0.1) feeds the engine a real context: kubeconfig, exec plugin with
//!   approval, SelfSubjectReview, store partition per identity, and the watches, on a
//!   tokio runtime of its own (see [`live`]).
//! - [`NoContextHost`] is the app before a pick: the context list and nothing else
//!   (no thread, no request). The launch rule ([`launch`]) chooses between them.
//!
//! The `kd` binary (`src/bin/kd.rs`) is the read-only command line around the live
//! host: `kd contexts`, `kd print-env`, `kd probe --context <ctx>`.
//!
//! # What a UI calls
//!
//! ```no_run
//! use kd_api::{Command, Event, Kind, ObjectKey};
//! use kd_shell::{Host, LiveConfig, generation_of, launch};
//!
//! # fn main() -> Result<(), kd_shell::HostError> {
//! # let cli = kd_shell::cli::CliArgs::default();
//! let Some((config, _settings_error, _migration)) = LiveConfig::from_process(&cli) else {
//!     return Ok(());
//! };
//! // The launch rule: a context to open, or the picker (nothing runs until a pick).
//! let (choice, _decision) = launch::plan(config);
//! // Start the engine thread; the waker runs on that thread after each tick with news.
//! let host = Host::start_with_waker(choice, || { /* request a redraw */ })?;
//! let pods = host.pods();              // ViewCell<PodRow>: load() each frame, lock-free
//! let events = host.events();          // bounded channel: drain() each frame
//! let commands = host.commands();      // unbounded, never blocks
//!
//! // Each frame: read the view and slice the visible rows synchronously.
//! let view = pods.load();
//! let rows: Vec<_> = view.window(0, 40).collect();
//!
//! // "Why?" on a Pod: the answer arrives as Event::ChainUpdated.
//! let start = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
//! commands.send(generation_of(&view), Command::RequestChain { start })?;
//! for message in events.drain() {
//!     if let Event::ChainUpdated { chain } = message.body { /* render */ let _ = chain; }
//! }
//! let status = host.status();          // phase, list progress, connection
//! let _ = (rows, status, host.now(), host.contexts());
//! host.shutdown()?;                    // also done on drop
//! # Ok(()) }
//! ```
//!
//! Threading rules and the waker are described in [`host`]; what a live host does at
//! start is in [`live`].
//!
//! # Modules
//!
//! Public: [`host`] (the handles of a running host and its status), [`contexts`] (the
//! context picker), [`launch`] (the launch rule, the no-context start and a
//! pick), [`live`] (the live host), [`issue_news`] (the new problems worth a notification),
//! [`new_version`] (the newer versions of the app, once the user asks for them),
//! [`palette`] (the flat index of the command palette,
//! which the private `palette_build` fills on the engine thread). The v0.1 shell:
//! [`app_startup`] (what a UI `main` calls after `early_startup`: the lock, the panic
//! hook and the relaunch after a core panic),
//! [`cli`] (flags shared by the UI and `kd`, `--print-env`), [`login_env`] (where the
//! environment of exec plugins comes from), [`lock`] (single instance), [`panic`](mod@panic)
//! (panic reports and restarts), [`logging`] (redacted, rotated logs), [`settings`]
//! (`settings.toml`, plugin approvals, app folders), [`migration`] (the app folders of
//! the old name, moved at startup) and [`terminal`] (the system terminal of exec and its
//! clipboard fallback, behind a launcher trait). Private and the
//! only ones that use kd-core: `detail` (the YAML request and the log session of the
//! detail view), `kinds` (the generic browser), `protected` (the confirmation, exec and
//! delete of the protected actions), `group` (the same action on every checked row),
//! `secret_values` ("Afficher les valeurs": the values
//! of the Secret open in the detail), `helm_content` (the content of the Helm release
//! open in the detail, on request), `exec_run` (the exec script and its terminal),
//! `live_runtime` (the threads of the live host), `status_parts` (status read from the
//! engine state). Also private, without kd-core: `clock`. The test `tests/public_api.rs`
//! checks that no public module names kd-core.
//!
//! With the `testkit` feature (UI tests only), `testkit` starts ready-made live hosts
//! over an in-process fake cluster (`testkit::start_live_in_process`); its private
//! half, `fake_cluster`, is a private module that uses kd-core. The data they serve
//! comes from modules that exist for the tests only (`testkit` or `cfg(test)`): `stories`
//! (the names of the stories of the generated dataset, public), `dataset` (its generator)
//! and `rng`.

// The key store the app uses over the one of the system (no kd-core).
pub mod app_key_store;
// The settings of the cluster assistant: base URL, model, the API key store (no kd-core).
pub mod assistant;
// The clusters of the page "All my clusters", each read once on a click (plain data;
// `live_runtime::clusters_io` reads them).
pub mod clusters;
pub mod contexts;
pub mod host;
// The new problems worth a notification, and who shows it (no kd-core).
pub mod issue_news;
// The launch rule: which context opens at launch, the no-context start, a pick.
pub mod launch;
// The newer versions of the app: the rule, the switch, the thread (no kd-core).
pub mod new_version;
// The flat index of the command palette (plain data, built on the engine thread).
pub mod palette;
// The files of a container: list, copy, prepare (plain data; `file_copies` holds them).
pub mod pod_files;
// The shells of the panel: list, draw, type (plain data; `shell_sessions` holds them).
pub mod pod_shell;
// The rules the page "Compliance" starts a new one from (`policy_starters` finds them).
pub mod policy_models;
// The upgrade and the roll back of a Helm release (plain data; `helm_changes` holds them).
pub mod release_changes;
// The names of the stories of the dataset the testkit serves (tests only).
#[cfg(any(test, feature = "testkit"))]
pub mod stories;

// v0.1 shell: command line, login-shell environment source,
// single-instance lock, panic hook and restarts, logs, settings and folders (and their
// move from the old name). `env` is
// private: it uses kd-core (the `--print-env` format); `cli::print_env` is its public
// entry.
pub mod app_startup;
pub mod cli;
pub mod diagnostic;
pub mod incident;
pub mod live;
pub mod lock;
pub mod logging;
pub mod login_env;
pub mod migration;
pub mod panic;
pub mod settings;
pub mod terminal;

// UI tests only (feature `testkit`): live hosts over an in-process fake cluster.
// `testkit` is public and names kd-api and kd-shell types only; `fake_cluster` is the
// private part that uses kd-core (`FakeApiServer`).
#[cfg(feature = "testkit")]
mod fake_cluster;
#[cfg(feature = "testkit")]
pub mod testkit;

// The cluster assistant on the engine thread (names kd-core); `assistant` is its public
// part (settings, key store).
mod assistant_host;
mod clock;
// The dry runs, the popup and the requests of a text to create (part of `protected`).
mod create;
// The generator of that dataset (tests only).
#[cfg(any(test, feature = "testkit"))]
mod dataset;
mod detail;
// What keeps the object of the detail that is being deleted (uses kd-core `deletion`).
mod deletion;
// The builder of the diagnostic report (names kd-core); `diagnostic` is its public face.
mod diagnostic_report;
mod env;
mod exec_run;
// The folder on screen and the copy that runs (uses kd-core `pod_files`); `pod_files` is
// their public face.
mod file_copies;
// The popup, the requests and the report of a group action (part of `protected`).
mod group;
// The roles and the bindings behind the page of the access rights (uses kd-core
// `access_rights`).
mod access;
// What the network policies let through between two ends (uses kd-core `talk`).
mod talk;
// What the workloads ask for beside what they used over 7 days (uses kd-core `sizing`).
mod sizing;
// What to settle before an upgrade of the cluster (uses kd-core `upgrade`).
mod upgrade;
// The rules of Kyverno and of Gatekeeper, and who breaks them (uses kd-core `compliance`).
mod compliance;
// What Trivy Operator and the policy engines wrote about what runs (uses kd-core `scans`).
mod scans;
// Two namespaces, of one cluster or of two, side by side (uses kd-core `compare`).
mod compare;
// What the incident report is told (uses kd-core `incident`); `incident` is its public face.
mod incident_host;
// "Afficher le contenu": the content of the Helm release open in the detail.
mod helm_content;
// The change of a release being prepared and those that run (uses kd-core `helm`);
// `release_changes` is their public face.
mod helm_changes;
// The generic browser: the table and detail of any kind.
mod kinds;
mod live_runtime;
// The builder of the palette index (reads kd-core state); `palette` is its public face.
mod palette_build;
// The models of new rules (uses kd-core `compliance`); `policy_models` is their public face.
mod policy_starters;
// The port-forwards of a live host (uses kd-core `port_forward`).
mod port_forward;
mod protected;
// The way of a request from the Service or the Ingress open in the detail (uses kd-core
// `reach`).
mod reach;
// The analyses of the Rollout of Argo Rollouts open in the detail (uses kd-core
// `argo_rollout`).
mod argo_runs;
// The versions of the Deployment open in the detail (uses kd-core `rollout`).
mod rollout;
// The road of a scale-up from the object open in the detail (uses kd-core `scaling`).
mod scaling;
// The CPU and memory of the past, read from the Prometheus of the cluster (uses kd-core
// `usage_history`).
mod usage_history;
// How full the volumes of the claims are, read from the same Prometheus (uses kd-core
// `usage_history`).
mod volume_usage;
mod volume_watch;
// "Afficher les valeurs": the values of the Secret open in the detail (uses kd-core
// `secret_values`).
mod secret_values;
// The shells of the panel and their terminals (uses kd-core `terminal`); `pod_shell` is
// their public face.
mod shell_sessions;
// The seeded random numbers of that generator (tests only).
#[cfg(any(test, feature = "testkit"))]
mod rng;
mod status_parts;

pub use assistant::{ApiKey, ApiKeyStore, AssistantPrefs, KeyPlace, MemoryKeyStore};
pub use contexts::{AuthKind, ContextEntry};
pub use diagnostic::ReportEnv;
pub use host::{
    CommandSender, EventReceiver, HostError, HostPhase, HostStatus, KindCount, ListProgress,
    MAX_RECENT_ERRORS, RecentError, ScopeState, Waker, generation_of,
};
pub use issue_news::IssueNotifier;
pub use live::{
    AddedKubeconfig, AddedState, ContextList, Host, HostChoice, LiveConfig, LiveHost, LiveTuning,
    NoContextHost, PluginEnv, PluginEnvSummary, can_i_list_all_namespaces, describe_plugin_env,
    read_contexts,
};
