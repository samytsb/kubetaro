//! Ready-made live hosts for UI tests (feature `testkit`): a real
//! [`LiveHost`](crate::LiveHost) wrapped in the [`Host`] the UI holds, over an
//! in-process fake cluster.
//!
//! Nothing here opens a socket or reads the machine: each scenario writes its own
//! kubeconfig, fake exec plugins (`/bin/sh` scripts) and app folders into a temporary
//! folder, and the host sends its API requests to an in-memory API server through the
//! real auth layer. `HOME`, `KUBECONFIG` and `~/.kube/config` are never read. The
//! engine, the store, the identity check, the exec approval and the watches are the
//! production code.
//!
//! # Use from a UI test
//!
//! Turn the feature on in the dev-dependencies of the UI only:
//!
//! ```toml
//! [dev-dependencies]
//! kd-shell = { path = "../shell", features = ["testkit"] }
//! ```
//!
//! ```no_run
//! use std::time::Duration;
//! use kd_shell::testkit::{Scenario, start_live_in_process};
//!
//! # fn main() -> Result<(), kd_shell::testkit::TestkitError> {
//! let live = start_live_in_process(Scenario::Healthy)?;
//! // Wait for the state the scenario is about (here: connected, S1 listed).
//! assert!(live.wait_until_settled(Duration::from_secs(30)));
//! let status = live.host.status();
//! let pods = live.host.pods();          // the same handles as any host
//! # let _ = (status, pods);
//! live.shutdown()?;                      // the host first, then the folder
//! # Ok(()) }
//! ```
//!
//! A UI that keeps the host in its own state takes it out with
//! [`InProcessLive::into_parts`] and keeps the [`InProcessCluster`] next to it: the
//! cluster holds the temporary folder (plugins, store) and must outlive the host.
//!
//! # Scenarios
//!
//! | [`Scenario`] | Context | What the UI gets | Settled when |
//! |---|---|---|---|
//! | `Healthy` | `kind-s1` (token) | connected, identity `kind-admin`, the S1 story (Pods, ExternalSecrets, stores, Secrets, Events); the GET of a Secret by name: in full with `Accept: application/json` (values [`secret_witness`]), else in metadata form; the `PATCH` of a Secret by name: 200, nothing stored | connected, lists done, every Pod listed |
//! | `ApprovalPending` | `kind-exec` (`kd-fake-plugin`) | `AwaitingApproval` and the approval request; `ApprovePlugin` connects to the S1 cluster, `RejectPlugin` fails with `auth.plugin_not_approved` | the approval is asked |
//! | `DeviceCode` | `aks-device` (`kubelogin`, approved) | `Interactive` with [`DEVICE_URL`] and [`DEVICE_CODE`]; `Cancel` stops the plugin | the device code is shown |
//! | `PluginTimeout` | `gke-timeout` (`gke-gcloud-auth-plugin`, approved, 2 s timeout) | `Failed` with `auth.plugin_timeout` and `gcloud auth login` | the failure is shown |
//! | `ExpiredCredentials` | `arn:aws:eks:eu-west-1:123456789012:cluster/payments` (`aws`, approved) | `Failed` with `auth.credentials_expired` and `aws sso login --profile dev` | the failure is shown |
//! | `IdentityDifferent` | `kind-s1` | the cache of `alice` at the first frame, "identité non confirmée" (the identity check answers after 0.5 s), then `IdentityStatus::Different` for `bob` with his own data | `Different`, lists done |
//! | `RbacLimited` | `kind-s1`, user `dev` | Pods, ExternalSecrets, SecretStores and Events refused cluster-wide: watched in `payments` and `web` (`AccessLimitReason::Rights`); ClusterSecretStores unreadable (`Unreadable`, cluster scope); the GET of a Secret by name: 403 (no values, its YAML refused) | both limits are known and the Pods of `payments` are live |
//! | `NamespaceCap` | `kind-s1`, namespace cap 2 | full rights, but the Secrets and ConfigMaps of more than 2 namespaces are wanted: `AccessLimitReason::NamespaceCap` (never a rights limit) | the cap is known, lists done |
//! | `Throttled` | `kind-s1` | the first Pod list answers 429 (`Retry-After: 1`): a `watch.throttled` recent error, then the S1 data | the 429 is recorded, every Pod listed |
//! | `StoreNotice` | `kind-s1` | the store of the previous session is corrupt: `Event::Notice` with `store.corrupt_rebuilt` (queued at start, drain the events), then the S1 data | connected, lists done |
//!
//! `IdentityDifferent` and `StoreNotice` run a first, hidden session before they return
//! (a second or two): it writes the cache that the scenario then shows.
//!
//! # Determinism
//!
//! The data is the small generated dataset (300 Pods, 6 namespaces, 30 nodes, 40
//! ExternalSecrets, fixed seed), dated from the start time, plus one running Pod ([`BARE_POD`]) in a namespace with no
//! ExternalSecret ([`BARE_NAMESPACE`]); the fake server answers every request of a scenario
//! ([`InProcessCluster::unmatched_requests`] stays empty). Timings come from real
//! threads: wait with [`InProcessLive::wait_until_settled`] (or
//! [`Host::wait_for`]) instead of sleeping. The exec scenarios need `/bin/sh` (macOS,
//! Linux).

use std::path::Path;
use std::time::Duration;

use thiserror::Error;

use crate::host::{HostError, HostStatus};
use crate::live::Host;
use crate::settings::AppDirs;

/// The device code [`Scenario::DeviceCode`] shows.
pub const DEVICE_CODE: &str = "KDTEST42";

/// The login URL [`Scenario::DeviceCode`] shows.
pub const DEVICE_URL: &str = "https://microsoft.com/devicelogin";

/// A namespace of every scenario's cluster that holds one Pod ([`BARE_POD`]) and no
/// ExternalSecret: its Secrets are watched only while something makes it interesting
/// (the selected Pod, a chain), so a test can see what a move starts there.
pub const BARE_NAMESPACE: &str = "scratch";

/// The one Pod of [`BARE_NAMESPACE`] (running, owned by nothing).
pub const BARE_POD: &str = "scratch-0";

/// The value of key `key` of the Secret `name` in the healthy clusters: what
/// "Afficher les valeurs" shows (and its YAML tab, in base64). A witness: a test can
/// check that it reaches nothing else (the assistant, a log, the store).
pub fn secret_witness(name: &str, key: &str) -> String {
    format!("kd-witness-{name}-{key}")
}

/// One API request the fake cluster received ([`InProcessCluster::requests`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecordedCall {
    /// The method (`GET`, `POST`).
    pub method: String,
    /// The path, without query (`/api/v1/namespaces/payments/secrets`).
    pub path: String,
    /// The request was a watch (`watch=1`).
    pub watch: bool,
}

/// One write the fake cluster received ([`InProcessCluster::writes`]): a request that is
/// not a read (a `PATCH`, a `DELETE`, a `PUT`, a `POST` that is not a review), with
/// what a test asserts of it exactly.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecordedWrite {
    /// The method (`PATCH`).
    pub method: String,
    /// The path, without query.
    pub path: String,
    /// The raw query, without `?`.
    pub query: Option<String>,
    /// The `Content-Type` header.
    pub content_type: Option<String>,
    /// The body, as text.
    pub body: String,
}

/// A ready-made situation of the live host (see the table of [`crate::testkit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scenario {
    /// Connected to a healthy cluster holding the S1 story.
    Healthy,
    /// An exec plugin waits for the user's approval.
    ApprovalPending,
    /// An exec plugin shows a URL and a device code, and waits.
    DeviceCode,
    /// An exec plugin never answers: `auth.plugin_timeout`.
    PluginTimeout,
    /// An exec plugin says its SSO session expired: `auth.credentials_expired`.
    ExpiredCredentials,
    /// The cache of another identity is hidden: `IdentityStatus::Different`.
    IdentityDifferent,
    /// Cluster-wide lists refused: per-namespace view, an unreadable cluster-scoped kind.
    RbacLimited,
    /// The namespace cap leaves namespaces out.
    NamespaceCap,
    /// The API answers 429 once.
    Throttled,
    /// The previous store was corrupt and is rebuilt: a `store.*` notice.
    StoreNotice,
}

impl Scenario {
    /// Every scenario, in the order of the table of [`crate::testkit`].
    pub const ALL: [Scenario; 10] = [
        Scenario::Healthy,
        Scenario::ApprovalPending,
        Scenario::DeviceCode,
        Scenario::PluginTimeout,
        Scenario::ExpiredCredentials,
        Scenario::IdentityDifferent,
        Scenario::RbacLimited,
        Scenario::NamespaceCap,
        Scenario::Throttled,
        Scenario::StoreNotice,
    ];

    /// The context the host of this scenario opens.
    pub fn context(self) -> &'static str {
        crate::fake_cluster::context_of(self)
    }
}

/// Why a scenario could not start.
#[derive(Debug, Error)]
pub enum TestkitError {
    /// The temporary folder, the kubeconfig or a plugin script could not be written.
    #[error("the testkit folder could not be written: {0}")]
    Io(#[from] std::io::Error),
    /// The fixture kubeconfig could not be read back (a testkit bug).
    #[error("the testkit kubeconfig is not usable: {code}")]
    Kubeconfig {
        /// The catalog code of the failure.
        code: kd_api::Code,
    },
    /// The live host could not start.
    #[error("the live host could not start: {0}")]
    Host(#[from] HostError),
    /// The hidden first session of the scenario did not settle in time.
    #[error("the first session of {scenario:?} did not settle in {waited:?}")]
    SeedTimeout {
        /// The scenario.
        scenario: Scenario,
        /// How long it was waited for.
        waited: Duration,
    },
}

/// Starts the live host of `scenario` without a waker (the test polls the host).
///
/// Returns at once with the first frame (the cache, if the scenario has one); the
/// connection goes on in the background. See [`InProcessLive::wait_until_settled`].
pub fn start_live_in_process(scenario: Scenario) -> Result<InProcessLive, TestkitError> {
    start(scenario, None)
}

/// Like [`start_live_in_process`], with a waker that the engine thread calls after each
/// tick with something new (as [`Host::start_with_waker`]).
pub fn start_live_in_process_with_waker(
    scenario: Scenario,
    waker: impl Fn() + Send + Sync + 'static,
) -> Result<InProcessLive, TestkitError> {
    start(scenario, Some(std::sync::Arc::new(waker)))
}

fn start(
    scenario: Scenario,
    waker: Option<crate::host::Waker>,
) -> Result<InProcessLive, TestkitError> {
    let fixture = crate::fake_cluster::Fixture::build(scenario)?;
    let host = fixture.start(None, waker)?;
    Ok(InProcessLive {
        host: Host::Live(host),
        cluster: InProcessCluster { fixture },
    })
}

/// A running scenario: the host and the fake cluster behind it.
///
/// The fields drop in order: the host stops before the cluster removes its folder.
#[derive(Debug)]
pub struct InProcessLive {
    /// The host, the same type a UI holds.
    pub host: Host,
    /// The fake cluster and the temporary folder; keep it while the host runs.
    pub cluster: InProcessCluster,
}

impl InProcessLive {
    /// Waits until the host shows what its scenario is about (the "Settled when"
    /// column of the [`crate::testkit`] table), at most `timeout`. Blocks: never call it
    /// on a UI thread.
    pub fn wait_until_settled(&self, timeout: Duration) -> bool {
        let scenario = self.cluster.scenario();
        let expected = self.cluster.fixture.expected_pods();
        self.host
            .wait_for(timeout, |status| is_settled(scenario, expected, status))
    }

    /// Whether `status` shows the settled state of the scenario.
    pub fn is_settled(&self, status: &HostStatus) -> bool {
        is_settled(
            self.cluster.scenario(),
            self.cluster.fixture.expected_pods(),
            status,
        )
    }

    /// The host and the cluster, for a UI that keeps the host in its own state. Keep the
    /// cluster at least as long as the host.
    pub fn into_parts(self) -> (Host, InProcessCluster) {
        (self.host, self.cluster)
    }

    /// Stops the host, then removes the temporary folder.
    pub fn shutdown(self) -> Result<(), HostError> {
        let InProcessLive { host, cluster } = self;
        let result = host.shutdown();
        drop(cluster);
        result
    }
}

/// The fake cluster of a scenario and its temporary folder (kubeconfig, plugins, app
/// folders). Dropping it removes the folder: stop every host started on it first.
#[derive(Debug)]
pub struct InProcessCluster {
    fixture: crate::fake_cluster::Fixture,
}

impl InProcessCluster {
    /// The scenario.
    pub fn scenario(&self) -> Scenario {
        self.fixture.scenario()
    }

    /// The fixture kubeconfig (every context of the table, the scenario's one current).
    pub fn kubeconfig(&self) -> &Path {
        self.fixture.kubeconfig()
    }

    /// The app folders of the host (cache, data, logs, config) in the temporary folder.
    pub fn dirs(&self) -> &AppDirs {
        self.fixture.dirs()
    }

    /// Starts another host on the same cluster and folders, for `context` (a context of
    /// [`InProcessCluster::kubeconfig`]): the in-app context switch of the picker. The
    /// scenario's first host should be stopped first, as the UI does. `waker` as in
    /// [`Host::start_with_waker`].
    pub fn start_context(
        &self,
        context: &str,
        waker: Option<Box<dyn Fn() + Send + Sync + 'static>>,
    ) -> Result<Host, HostError> {
        let waker = waker.map(|waker| std::sync::Arc::from(waker) as crate::host::Waker);
        self.fixture.start(Some(context), waker).map(Host::Live)
    }

    /// Answers every `GET` of `path` with the JSON `body` from now on; `media_type`: the one
    /// of the answer, `application/json` when it is `None`.
    pub fn serve(&self, path: &str, media_type: Option<&str>, body: &str) {
        self.fixture.serve(path, media_type, body);
    }

    /// How many API requests the fake cluster received.
    pub fn request_count(&self) -> usize {
        self.fixture.request_count()
    }

    /// Every API request the fake cluster received, in order: method, path (without
    /// query) and whether it was a watch. No header and no body: a test checks what
    /// the host asked for, never with which credentials.
    pub fn requests(&self) -> Vec<RecordedCall> {
        self.fixture.requests()
    }

    /// Every write the fake cluster received, in order, with its query, content type and
    /// body: a test checks exactly what a confirmed action sent, and that nothing was
    /// sent before. Never the `Authorization` header.
    pub fn writes(&self) -> Vec<RecordedWrite> {
        self.fixture.writes()
    }

    /// The requests no route answered (`GET /path`), which should stay empty: a
    /// non-empty list means the scenario misses a route for what the host asked.
    pub fn unmatched_requests(&self) -> Vec<String> {
        self.fixture.unmatched_requests()
    }
}

/// Whether `status` shows the settled state of `scenario`; `expected_pods` is the
/// number of Pods the scenario serves cluster-wide.
fn is_settled(scenario: Scenario, expected_pods: usize, status: &HostStatus) -> bool {
    use kd_api::connection::{AccessLimitReason, ConnectionState, IdentityStatus};
    use kd_api::{Code, Freshness, Kind};

    let connection = &status.connection;
    let connected = connection.state == ConnectionState::Connected;
    // Every list of the S1 cluster is done and live: the phase alone is not enough, a
    // list that did not start yet is not waited for by it.
    let is_live = |kind: Kind, namespace: Option<&str>| {
        status.freshness(kind, namespace) == Some(&Freshness::Live)
    };
    let listed = connected
        && status.phase == crate::HostPhase::Live
        && [
            Kind::Pod,
            Kind::ExternalSecret,
            Kind::SecretStore,
            Kind::ClusterSecretStore,
            Kind::Event,
        ]
        .into_iter()
        .all(|kind| is_live(kind, None))
        && is_live(Kind::Secret, Some(crate::stories::S1_NAMESPACE))
        && is_live(Kind::ConfigMap, Some(crate::stories::S1_NAMESPACE));
    let all_pods = status.object_count(Kind::Pod) == expected_pods;
    let failed_with = |wanted: Code| matches!(&connection.state, ConnectionState::Failed { failure } if failure.code == wanted);
    let has_limit = |kind: Kind, wanted: fn(&AccessLimitReason) -> bool| {
        connection
            .limits
            .iter()
            .any(|limit| limit.kind == kind && wanted(&limit.reason))
    };
    match scenario {
        Scenario::Healthy | Scenario::StoreNotice => {
            listed && all_pods && connection.identity.is_confirmed()
        }
        Scenario::ApprovalPending => {
            connection.approval.is_some()
                && matches!(connection.state, ConnectionState::AwaitingApproval { .. })
        }
        Scenario::DeviceCode => matches!(
            &connection.state,
            ConnectionState::Interactive {
                device_code: Some(_),
                ..
            }
        ),
        Scenario::PluginTimeout => failed_with(Code::AuthPluginTimeout),
        Scenario::ExpiredCredentials => failed_with(Code::AuthCredentialsExpired),
        Scenario::IdentityDifferent => {
            listed && all_pods && matches!(connection.identity, IdentityStatus::Different { .. })
        }
        Scenario::RbacLimited => {
            connected
                && has_limit(Kind::Pod, |reason| {
                    matches!(reason, AccessLimitReason::Rights { .. })
                })
                && has_limit(Kind::ClusterSecretStore, |reason| {
                    matches!(reason, AccessLimitReason::Unreadable { .. })
                })
                && is_live(Kind::Pod, Some(crate::stories::S1_NAMESPACE))
        }
        Scenario::NamespaceCap => {
            listed
                && connection
                    .limits
                    .iter()
                    .any(|limit| matches!(limit.reason, AccessLimitReason::NamespaceCap { .. }))
        }
        Scenario::Throttled => {
            listed
                && all_pods
                && status
                    .errors
                    .iter()
                    .any(|error| error.code == Code::WatchThrottled)
        }
    }
}

/// `value` with `text` after every text it holds, for a test that nothing of it can carry: a
/// field its type gains later is in too. A word of the code (a state, a reason) stays as it
/// is, or the value could not be read back.
pub fn with_text_everywhere<T>(value: &T, text: &str) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    fn places(value: &serde_json::Value, at: &str, found: &mut Vec<String>) {
        match value {
            serde_json::Value::String(_) => found.push(at.to_string()),
            serde_json::Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    places(item, &format!("{at}/{index}"), found);
                }
            }
            serde_json::Value::Object(fields) => {
                for (name, field) in fields {
                    places(field, &format!("{at}/{name}"), found);
                }
            }
            _ => {}
        }
    }
    let mut json = serde_json::to_value(value).expect("the value is written");
    let mut found = Vec::new();
    places(&json, "", &mut found);
    for place in found {
        let Some(field) = json.pointer_mut(&place) else {
            continue;
        };
        let before = field.clone();
        *field = format!("{}{text}", before.as_str().unwrap_or_default()).into();
        if serde_json::from_value::<T>(json.clone()).is_err()
            && let Some(field) = json.pointer_mut(&place)
        {
            *field = before;
        }
    }
    serde_json::from_value(json).expect("the value is read back")
}
