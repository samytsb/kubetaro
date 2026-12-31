//! Fixture data for headless renders and tests, built from kd-api types only:
//! - screen 2 ([`screen_two`]): a Pods table resyncing from the cache, one selected
//!   row, a frozen order, a possibly stale watch;
//! - the ESO view ([`eso_view`]): KPIs, segments, the 24 h history, the chain of the
//!   failing ExternalSecret; and the S1 chain of a Pod ([`s1_pod_chain`]);
//! - the first launch (frame A7, [`welcome`]): the five contexts of the mockup and a
//!   live window with no context open, before its first pick;
//! - the twelve contexts of the picker ([`fixture_contexts`], made up: no kubeconfig is
//!   read) and the dashboard overview ([`overview`], [`overview_data`]);
//! - the Nodes and the Pods of the Overview ([`fleet`]): 1 to 500 Nodes, calm, refused, in part, offline, empty;
//! - the checked rows of a list and the popup of a group action ([`group`]);
//! - the connection: every fixture but frame A7 is connected as [`FIXTURE_USER`], its
//!   identity confirmed ([`healthy_connection`]), as the live host reports a healthy
//!   session. A fixture renders as the live host does, so a page shows a banner or a
//!   dialog only when its test sets one.
//!
//! Times: the cache is from 13/11 18:31 (UTC) and "now" is the next morning,
//! 14/11 09:12. Render it with `Catalog::french_utc()`.

use kd_api::chain::{
    CHAIN_SCHEMA_VERSION, Certainty, ChainDocument, ChainEdge, ChainNode, ChainOutcome, ChainTrack,
    Fix, GlobalLabel, NodeId, NodeRole, SiblingGroup, StatusCount, TrackSeverity,
};
use kd_api::charts::{
    ESO_HISTORY_HOURS, EsoHistory, EsoHistoryRow, EsoHour, EsoKpis, EsoSegments, OldestSuccess,
};
use kd_api::connection::{ConnectionState, ConnectionStatus, IdentityStatus};
use kd_api::overview::{OverviewBucket, OverviewRange, OverviewSeries};
use kd_api::rows::{EsoSyncState, ExternalSecretRow, PodRow, ReadyCount, Severity, StoreRefRow};
use kd_api::view::{SectionFreshness, TableId, TableSnapshot};
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, UnixMillis};
use kd_shell::{AuthKind, ContextEntry, HostPhase, HostStatus, ListProgress};

use kd_api::detail::{
    ConditionState, ConditionView, ContainerRole, ContainerStateView, ContainerView, DetailEvent,
    DetailEventType, DetailHeader, DetailPresence, DetailStatus, DetailSummary, DetailTab,
    DetailView, EventsRead, ExternalSecretSummary, KeyList, KeysSummary, LastTerminatedView,
    LogLine, LogState, LogTarget, MetadataView, OwnerView, PodReference, PodSummary, StoreSummary,
};

use crate::source::{Fixture, HostData, KubeconfigSource};
use crate::state::{DetailUi, Region, Screen, UiState};

pub mod access;
pub mod application_set;
pub mod argo;
pub mod argo_rollout;
pub mod changes;
pub mod clusters;
pub mod compare;
pub mod compliance;
pub mod deletion;
pub mod fleet;
pub mod group;
pub mod helm;
pub mod helm_change;
pub mod incident;
pub mod overview;
pub mod reach;
pub mod scaling;
pub mod scans;
pub mod sizing;
pub mod talk;
pub mod upgrade;
pub mod usage;
pub mod usage_history;
pub mod volume_usage;

/// 13/11/2026 18:31 UTC: when the cached state was observed.
pub const CACHE_AT: UnixMillis = 1_794_594_660_000;

/// 14/11/2026 09:12 UTC: the host clock of the fixture.
pub const NOW: UnixMillis = CACHE_AT + (14 * 60 + 41) * MINUTE;

/// 14/11/2026 09:09 UTC: the last proof of life of the stale `Pods/batch` watch.
pub const BATCH_LAST_PROOF: UnixMillis = NOW - 3 * MINUTE;

/// The selected row of screen 2.
pub const SELECTED_POD: &str = "checkout-api-7f9c4d-x2k8q";

/// The long name truncated in the middle on screen 2.
pub const LONG_POD_NAME: &str = "ingest-worker-eu-west-1-shard-07-5d8f7c9b6-q2w9x";

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// One row of the screen 2 table: name, namespace, ready, status, restarts, node, age.
type PodLine = (
    &'static str,
    &'static str,
    (u32, u32),
    &'static str,
    u32,
    Option<&'static str>,
    i64,
);

/// The rows of the screen 2 Pods table, in its order (severity first).
#[rustfmt::skip]
const SCREEN_TWO_PODS: [PodLine; 21] = [
    ("checkout-api-7f9c4d-m4q7r", "checkout", (1, 2), "CreateContainerConfigError", 0, Some("ip-10-0-12-41"), 7 * MINUTE),
    (SELECTED_POD, "checkout", (1, 2), "CreateContainerConfigError", 0, Some("ip-10-0-13-9"), 7 * MINUTE),
    ("checkout-api-7f9c4d-z9p2l", "checkout", (1, 2), "CreateContainerConfigError", 0, Some("ip-10-0-14-77"), 7 * MINUTE),
    ("etl-loader-6b9c7d4f8-v5k2s", "data", (0, 1), "OOMKilled", 7, Some("ip-10-0-15-120"), 52 * MINUTE),
    (LONG_POD_NAME, "ingest", (0, 1), "CrashLoopBackOff", 23, Some("ip-10-0-12-41"), 2 * HOUR),
    ("payments-webhook-84f5c9-h7k3n", "payments", (0, 1), "CrashLoopBackOff", 5, Some("ip-10-0-13-9"), 18 * MINUTE),
    ("report-gen-28841130-7xk2p", "batch", (0, 1), "Pending", 0, None, 4 * MINUTE),
    ("opensearch-data-2", "search", (0, 1), "Pending", 0, None, 11 * MINUTE),
    ("prometheus-k8s-1", "monitoring", (0, 2), "Init:1/3", 0, Some("ip-10-0-14-77"), 41 * SECOND),
    ("storefront-5d7b8c-k2j9w", "web", (1, 1), "Terminating", 0, Some("ip-10-0-11-8"), 3 * DAY),
    ("redis-0", "cache", (1, 1), "Running", 0, Some("ip-10-0-11-8"), 12 * DAY),
    ("redis-1", "cache", (1, 1), "Running", 0, Some("ip-10-0-14-77"), 12 * DAY),
    ("checkout-api-6d5b8f-2rtx9", "checkout", (2, 2), "Running", 0, Some("ip-10-0-15-120"), 2 * DAY),
    ("checkout-worker-5b8d6f-m4p7z", "checkout", (1, 1), "Running", 1, Some("ip-10-0-12-41"), 2 * DAY),
    ("aws-node-4kd9x", "kube-system", (2, 2), "Running", 1, Some("ip-10-0-12-41"), 41 * DAY),
    ("coredns-7db6d8ff4d-8xk2p", "kube-system", (1, 1), "Running", 0, Some("ip-10-0-13-9"), 41 * DAY),
    ("grafana-6f7c9d-h4t8n", "monitoring", (1, 1), "Running", 0, Some("ip-10-0-14-77"), 6 * DAY),
    ("payments-api-6c8b7d-r9t2v", "payments", (2, 2), "Running", 0, Some("ip-10-0-15-120"), 3 * DAY),
    ("stripe-sync-7c9f8b-l6d2q", "payments", (1, 1), "Running", 0, Some("ip-10-0-11-8"), 3 * DAY),
    ("report-gen-28841100-p8m3d", "batch", (0, 1), "Completed", 0, Some("ip-10-0-15-120"), 34 * MINUTE),
    ("report-gen-28841070-c4j8v", "batch", (0, 1), "Completed", 0, Some("ip-10-0-13-9"), 64 * MINUTE),
];

/// The severity the core gives to the statuses of the fixture.
fn severity_of(status: &str) -> Severity {
    match status {
        "CreateContainerConfigError" | "OOMKilled" | "CrashLoopBackOff" => Severity::Failing,
        "Pending" | "Terminating" => Severity::Progressing,
        status if status.starts_with("Init:") => Severity::Progressing,
        _ => Severity::Healthy,
    }
}

/// A Pod row.
pub fn pod_row(line: PodLine, now: UnixMillis) -> PodRow {
    let (name, namespace, (ready, total), status, restarts, node, age) = line;
    PodRow {
        key: ObjectKey::namespaced(Kind::Pod, namespace, name),
        ready: ReadyCount { ready, total },
        status: status.to_string(),
        severity: severity_of(status),
        restarts,
        last_restart_at: (restarts > 0).then_some(now - 5 * MINUTE),
        node: node.map(str::to_string),
        created_at: now - age,
        labels: Default::default(),
        meters: Default::default(),
        deleted: false,
    }
}

/// The Pods view of screen 2.
pub fn screen_two_pods() -> TableSnapshot<PodRow> {
    screen_two_pods_at(NOW)
}

/// The Pods view of screen 2, with ages counted from `now`.
fn screen_two_pods_at(now: UnixMillis) -> TableSnapshot<PodRow> {
    let mut view = TableSnapshot::empty(TableId::Pods);
    view.context_gen = 1;
    view.view_gen = 42;
    for line in SCREEN_TWO_PODS {
        view.rows.push_back_mut(pod_row(line, now));
    }
    view.unfiltered_count = 49_870;
    view.selected = Some(ObjectKey::namespaced(Kind::Pod, "checkout", SELECTED_POD));
    view.frozen = true;
    view.pending_updates = 14;
    view.sections = vec![
        SectionFreshness {
            kind: Kind::Pod,
            namespace: Some("batch".to_string()),
            freshness: Freshness::PossiblyStale {
                last_proof: BATCH_LAST_PROOF,
            },
            undecoded: 0,
        },
        SectionFreshness {
            kind: Kind::Pod,
            namespace: Some("checkout".to_string()),
            freshness: Freshness::Cache { at: CACHE_AT },
            undecoded: 0,
        },
    ];
    view
}

/// A small ExternalSecrets view (64 objects, one failing), for the sidebar counters.
pub fn screen_two_external_secrets() -> TableSnapshot<ExternalSecretRow> {
    let mut view = TableSnapshot::empty(TableId::ExternalSecrets);
    view.context_gen = 1;
    view.view_gen = 41;
    for index in 0..64 {
        let failing = index == 0;
        let name = if failing {
            "db-creds".to_string()
        } else {
            format!("app-secret-{index:02}")
        };
        view.rows.push_back_mut(ExternalSecretRow {
            key: ObjectKey::namespaced(Kind::ExternalSecret, "checkout", &name),
            store: StoreRefRow {
                kind: "SecretStore".to_string(),
                name: "aws-sm-checkout".to_string(),
            },
            state: if failing {
                EsoSyncState::Failing
            } else {
                EsoSyncState::Synced
            },
            severity: if failing {
                Severity::Failing
            } else {
                Severity::Healthy
            },
            last_success_at: Some(NOW - (index + 1) * 10 * MINUTE),
            failing_since: failing.then_some(CACHE_AT),
            labels: Default::default(),
            deleted: false,
        });
    }
    view.unfiltered_count = 64;
    view
}

/// The host status of screen 2: the Pods list resyncing, 12 000 of about 50 000.
pub fn screen_two_status() -> HostStatus {
    HostStatus {
        status_gen: 7,
        now: NOW,
        phase: HostPhase::Loading,
        connection: healthy_connection(),
        lists: vec![
            ListProgress {
                kind: Kind::ExternalSecret,
                namespace: None,
                received: 64,
                expected: 64,
                done: true,
            },
            ListProgress {
                kind: Kind::Pod,
                namespace: None,
                received: 12_000,
                expected: 50_000,
                done: false,
            },
        ],
        ..HostStatus::default()
    }
}

/// The overview fixture at `now` for `range` ([`overview::fixture`]: the summary and
/// the series), put in `data` as the host would have sent it.
pub fn overview_data(data: &mut HostData, now: UnixMillis, range: OverviewRange) {
    let (summary, series) = overview::fixture(now, range);
    data.overview_summary = Some(Box::new(summary));
    data.overview_series = Some(Box::new(series));
}

// ------------------------------------------------------------------ the fixture contexts

/// The context the fixture contexts have open (the current one, listed first).
pub const FIXTURE_CONTEXT: &str = "kind-kwok-bench";

/// The user the fixtures are connected as ([`healthy_connection`]).
pub const FIXTURE_USER: &str = "kind-admin";

/// The connection of a healthy session, as the live host reports it: connected, the
/// identity confirmed as [`FIXTURE_USER`] (group `system:masters`). So no banner shows,
/// and the protected actions are enabled behind their confirmation popup. The
/// context is the current one of the list (`context: None`). A test about an identity
/// that is not confirmed sets it on its fixture itself.
pub fn healthy_connection() -> ConnectionStatus {
    ConnectionStatus {
        context: None,
        state: ConnectionState::Connected,
        identity: IdentityStatus::Confirmed {
            user: FIXTURE_USER.to_string(),
            groups: vec!["system:masters".to_string()],
        },
        ..ConnectionStatus::default()
    }
}

/// The kubeconfig files the fixture contexts come from (made up: no kubeconfig is
/// read).
pub const FIXTURE_KUBECONFIG_FILES: [&str; 2] = ["~/.kube/config", "~/.kube/lab.yaml"];

/// Where the fixture contexts come from: [`FIXTURE_KUBECONFIG_FILES`].
pub fn fixture_kubeconfig() -> KubeconfigSource {
    KubeconfigSource {
        files: FIXTURE_KUBECONFIG_FILES
            .iter()
            .map(std::path::PathBuf::from)
            .collect(),
        ..KubeconfigSource::default()
    }
}

/// One fixture context: name, server, auth, default namespace, cache age in days.
type FixtureRow = (
    &'static str,
    &'static str,
    AuthKind,
    Option<&'static str>,
    Option<i64>,
);

/// The twelve fixture contexts of the context picker, the current one
/// ([`FIXTURE_CONTEXT`]) first. `now` dates the caches.
pub fn fixture_contexts(now: UnixMillis) -> Vec<ContextEntry> {
    let exec = |plugin: &str| AuthKind::Exec {
        plugin: plugin.to_string(),
    };
    let rows: [FixtureRow; 12] = [
        (
            FIXTURE_CONTEXT,
            "127.0.0.1:6443",
            AuthKind::ClientCertificate,
            None,
            Some(0),
        ),
        (
            "prod-eu-west",
            "api.prod-eu-west.example.internal:443",
            exec("aws"),
            Some("payments"),
            Some(1),
        ),
        (
            "prod-us-east",
            "api.prod-us-east.example.internal:443",
            exec("aws"),
            None,
            Some(6),
        ),
        (
            "staging-eu",
            "api.staging-eu.example.internal:443",
            exec("aws"),
            Some("checkout"),
            Some(2),
        ),
        (
            "gke_acme-data_europe-west1_analytics",
            "34.76.12.8:443",
            exec("gke-gcloud-auth-plugin"),
            None,
            Some(14),
        ),
        (
            "arn:aws:eks:eu-west-1:123456789012:cluster/payments",
            "a1b2c3d4e5.gr7.eu-west-1.eks.example.com:443",
            exec("aws"),
            None,
            None,
        ),
        (
            "aks-shared-dev",
            "aks-shared-dev-dns.hcp.westeurope.example.io:443",
            exec("kubelogin"),
            None,
            Some(30),
        ),
        (
            "k3d-lab",
            "0.0.0.0:41235",
            AuthKind::ClientCertificate,
            None,
            Some(3),
        ),
        (
            "minikube",
            "192.168.49.2:8443",
            AuthKind::ClientCertificate,
            Some("default"),
            None,
        ),
        (
            "docker-desktop",
            "kubernetes.docker.internal:6443",
            AuthKind::ClientCertificate,
            None,
            Some(45),
        ),
        (
            "rancher-edge-03",
            "rancher.example.internal:443",
            AuthKind::Token,
            Some("edge"),
            Some(9),
        ),
        (
            "legacy-oidc",
            "legacy.example.internal:6443",
            AuthKind::Oidc,
            None,
            None,
        ),
    ];
    rows.into_iter()
        .map(|(name, server, auth, namespace, cache_days)| ContextEntry {
            name: name.to_string(),
            server: server.to_string(),
            auth,
            namespace: namespace.map(str::to_string),
            cached_at: cache_days.map(|days| now - days * DAY),
            current: name == FIXTURE_CONTEXT,
            kubeconfig_current: name == FIXTURE_CONTEXT,
            short_name: fixture_short_name(name),
        })
        .collect()
}

/// The short name of a fixture context: the segment after `cluster/` of an EKS ARN,
/// the cluster of a GKE name, otherwise the whole name.
fn fixture_short_name(name: &str) -> String {
    if let Some((_, cluster)) = name.split_once(":cluster/") {
        return cluster.to_string();
    }
    if let Some(rest) = name.strip_prefix("gke_") {
        let parts: Vec<&str> = rest.split('_').collect();
        if let [_, _, cluster] = parts.as_slice() {
            return (*cluster).to_string();
        }
    }
    name.to_string()
}

// ------------------------------------------------------------------ first launch (frame A7)

/// 24/11/2026 10:00 UTC: the clock of the first-launch fixtures.
pub const WELCOME_NOW: UnixMillis = 1_795_514_400_000;

/// The home folder of the first-launch fixtures (shown as `~`).
pub const WELCOME_HOME: &str = "/Users/kd";

/// The five contexts of frame A7: `prod-eu-west` (the kubeconfig's current context,
/// opened yesterday), `staging-eu` (3 days ago), `kind-kwok-bench` (on 17/11),
/// `prod-us-east` (never) and `legacy-oidc` (oidc, not supported). `open` marks the
/// context the app has open (and opened today), if any.
pub fn welcome_contexts(now: UnixMillis, open: Option<&str>) -> Vec<ContextEntry> {
    const HOUR: UnixMillis = 3_600_000;
    let exec = || AuthKind::Exec {
        plugin: "aws".to_string(),
    };
    let rows: [(&str, &str, AuthKind, Option<UnixMillis>); 5] = [
        (
            "prod-eu-west",
            "api.prod-eu-west.example.internal",
            exec(),
            Some(now - 26 * HOUR),
        ),
        (
            "staging-eu",
            "api.staging-eu.example.internal",
            exec(),
            Some(now - 3 * 24 * HOUR),
        ),
        (
            "kind-kwok-bench",
            "127.0.0.1:6443",
            AuthKind::ClientCertificate,
            Some(now - 7 * 24 * HOUR - 48 * 60_000),
        ),
        (
            "prod-us-east",
            "api.prod-us-east.example.internal",
            exec(),
            None,
        ),
        (
            "legacy-oidc",
            "legacy.example.internal:6443",
            AuthKind::Oidc,
            None,
        ),
    ];
    rows.into_iter()
        .map(|(name, server, auth, cached_at)| {
            let current = open == Some(name);
            ContextEntry {
                name: name.to_string(),
                server: server.to_string(),
                auth,
                namespace: None,
                cached_at: if current {
                    Some(now - 60_000)
                } else {
                    cached_at
                },
                current,
                kubeconfig_current: name == "prod-eu-west",
                short_name: name.to_string(),
            }
        })
        .collect()
}

/// A live window before its first pick: no host runs (phase
/// [`HostPhase::NoContext`], offline, no context), `contexts` read from `kubeconfig`.
pub fn no_context(contexts: Vec<ContextEntry>, kubeconfig: KubeconfigSource) -> Fixture {
    let status = HostStatus {
        now: WELCOME_NOW,
        phase: HostPhase::NoContext,
        ..HostStatus::default()
    };
    let mut fixture = Fixture::new(
        TableSnapshot::empty(TableId::Pods),
        TableSnapshot::empty(TableId::ExternalSecrets),
        status,
        WELCOME_NOW,
    );
    fixture.status.connection.state = ConnectionState::Offline;
    fixture.contexts = contexts;
    fixture.kubeconfig = kubeconfig;
    fixture
}

/// The first launch of frame A7: the five contexts of `~/.kube/config`, none open.
pub fn welcome() -> Fixture {
    no_context(
        welcome_contexts(WELCOME_NOW, None),
        KubeconfigSource {
            files: vec![std::path::PathBuf::from(WELCOME_HOME).join(".kube/config")],
            error: None,
            home: Some(std::path::PathBuf::from(WELCOME_HOME)),
            added: Vec::new(),
        },
    )
}

/// The kubeconfig files opened in the app of [`welcome_files`] (under
/// [`WELCOME_HOME`]): one read, one missing, one that cannot be read.
pub const WELCOME_OPENED_FILES: [&str; 3] = [
    "work/kwok-lab.yaml",
    "Downloads/old-staging.yaml",
    "tmp/broken.yaml",
];

/// The context of `~/work/kwok-lab.yaml` in [`welcome_files`].
pub const WELCOME_OPENED_CONTEXT: &str = "kind-kwok-lab";

/// The first launch of frame A7 with kubeconfig files opened in the app in an earlier
/// session (remembered): `~/work/kwok-lab.yaml` read (it adds `kind-kwok-lab`,
/// `127.0.0.1:7443`, client certificate, never opened), `~/Downloads/old-staging.yaml`
/// missing, `~/tmp/broken.yaml` not a kubeconfig (at `users[0].user.exec`). The
/// contexts come from `~/.kube/config` and `~/work/kwok-lab.yaml`.
pub fn welcome_files() -> Fixture {
    use kd_shell::{AddedKubeconfig, AddedState};
    let home = std::path::PathBuf::from(WELCOME_HOME);
    let [lab, staging, broken] = WELCOME_OPENED_FILES.map(|file| home.join(file));
    let mut contexts = welcome_contexts(WELCOME_NOW, None);
    contexts.push(ContextEntry {
        name: WELCOME_OPENED_CONTEXT.to_string(),
        server: "127.0.0.1:7443".to_string(),
        auth: AuthKind::ClientCertificate,
        namespace: None,
        cached_at: None,
        current: false,
        kubeconfig_current: false,
        short_name: WELCOME_OPENED_CONTEXT.to_string(),
    });
    let path_of = |path: &std::path::Path| {
        (
            kd_api::codes::param::PATH.to_string(),
            path.display().to_string(),
        )
    };
    let added = vec![
        AddedKubeconfig {
            path: lab.clone(),
            state: AddedState::Read {
                contexts: vec![WELCOME_OPENED_CONTEXT.to_string()],
            },
        },
        AddedKubeconfig {
            path: staging.clone(),
            state: AddedState::Failed {
                code: kd_api::Code::AuthKubeconfigNotFound,
                params: [path_of(&staging)].into_iter().collect(),
            },
        },
        AddedKubeconfig {
            path: broken.clone(),
            state: AddedState::Failed {
                code: kd_api::Code::AuthKubeconfigInvalid,
                params: [
                    path_of(&broken),
                    (
                        kd_api::codes::param::JSON_PATH.to_string(),
                        "users[0].user.exec".to_string(),
                    ),
                ]
                .into_iter()
                .collect(),
            },
        },
    ];
    no_context(
        contexts,
        KubeconfigSource {
            files: vec![home.join(".kube/config"), lab],
            error: None,
            home: Some(home),
            added,
        },
    )
}

/// The UI state of a start with no context: the picker open and pinned, its highlight
/// on the kubeconfig's current context.
pub fn welcome_ui(fixture: &Fixture) -> UiState {
    let mut ui = UiState::default();
    ui.picker.pinned = true;
    let _focus =
        crate::picker::open_picker(&mut ui, crate::picker::default_highlight(&fixture.contexts));
    ui
}

/// The whole screen 2 fixture, with the twelve fixture contexts.
pub fn screen_two() -> Fixture {
    let mut fixture = Fixture::new(
        screen_two_pods(),
        screen_two_external_secrets(),
        screen_two_status(),
        NOW,
    );
    fixture.contexts = fixture_contexts(NOW);
    fixture.kubeconfig = fixture_kubeconfig();
    fixture
}

// ------------------------------------------------------------------ ESO view (screens 3 + 4)

/// 13/11/2026 21:47 UTC: the host clock of the ESO view and chain fixtures (the same
/// evening; the ExternalSecret has been failing since 18:31).
pub const ESO_NOW: UnixMillis = CACHE_AT + (3 * 60 + 16) * MINUTE;

/// 13/11/2026 18:29 UTC: the last successful sync of the failing ExternalSecret.
pub const LAST_SUCCESS_AT: UnixMillis = CACHE_AT - 2 * MINUTE;

/// The failing ExternalSecret of the ESO fixture (and its Secret).
pub const FAILING_EXTERNAL_SECRET: &str = "db-creds";

/// The namespace of the ESO fixture's failing objects.
pub const ESO_NAMESPACE: &str = "checkout";

/// The SecretStore in error.
pub const FAILING_STORE: &str = "aws-sm-checkout";

/// The start Pod of the S1 chain.
pub const S1_START_POD: &str = SELECTED_POD;

/// The kubelet message of the S1 Pods.
pub const S1_KUBELET_MESSAGE: &str = "couldn't find key password in Secret checkout/db-creds";

/// The provider refusal of the store in error.
pub const STORE_MESSAGE: &str =
    "AccessDenied: Not authorized to perform sts:AssumeRoleWithWebIdentity";

/// The ESO error message.
pub const EXTERNAL_SECRET_MESSAGE: &str = "could not get secret data from provider";

/// The reason of the Ready condition of the store in error (scenario S1).
pub const STORE_REASON: &str = "ValidationFailed";

/// The reason of the Ready condition of the failing ExternalSecret.
pub const EXTERNAL_SECRET_REASON: &str = "SecretSyncedError";

/// The kubelet waiting reason of the S1 Pods.
pub const POD_REASON: &str = "CreateContainerConfigError";

/// The key of the failing ExternalSecret.
pub fn failing_external_secret() -> ObjectKey {
    ObjectKey::namespaced(Kind::ExternalSecret, ESO_NAMESPACE, FAILING_EXTERNAL_SECRET)
}

/// One ExternalSecret row.
fn external_secret_row(
    namespace: &str,
    name: &str,
    store: &str,
    state: EsoSyncState,
    last_success_at: UnixMillis,
) -> ExternalSecretRow {
    let severity = match state {
        EsoSyncState::Failing => Severity::Failing,
        EsoSyncState::Late => Severity::Progressing,
        EsoSyncState::Synced | EsoSyncState::Unknown => Severity::Healthy,
    };
    ExternalSecretRow {
        key: ObjectKey::namespaced(Kind::ExternalSecret, namespace, name),
        store: StoreRefRow {
            kind: "SecretStore".to_string(),
            name: store.to_string(),
        },
        state,
        severity,
        last_success_at: Some(last_success_at),
        failing_since: (state == EsoSyncState::Failing).then_some(CACHE_AT),
        labels: Default::default(),
        deleted: false,
    }
}

/// The ExternalSecrets view of the ESO view: 64 objects, 1 failing,
/// 2 late, 61 synced, severity first, the failing one selected.
pub fn eso_external_secrets() -> TableSnapshot<ExternalSecretRow> {
    let mut view = TableSnapshot::empty(TableId::ExternalSecrets);
    view.context_gen = 1;
    view.view_gen = 77;
    view.rows.push_back_mut(external_secret_row(
        ESO_NAMESPACE,
        FAILING_EXTERNAL_SECRET,
        FAILING_STORE,
        EsoSyncState::Failing,
        LAST_SUCCESS_AT,
    ));
    for (name, store) in [
        ("search-api-key", "vault-prod"),
        ("smtp-relay", "aws-secrets-manager"),
    ] {
        view.rows.push_back_mut(external_secret_row(
            "platform",
            name,
            store,
            EsoSyncState::Late,
            ESO_NOW - 3 * HOUR - 12 * MINUTE,
        ));
    }
    let namespaces = ["checkout", "data", "payments", "search", "web"];
    let stores = ["aws-sm-checkout", "vault-prod", "aws-secrets-manager"];
    for index in 0..61_usize {
        let namespace = namespaces[index % namespaces.len()];
        let store = stores[index % stores.len()];
        let minutes = i64::try_from(index % 50).unwrap_or(0) + 1;
        view.rows.push_back_mut(external_secret_row(
            namespace,
            &format!("{namespace}-secret-{index:02}"),
            store,
            EsoSyncState::Synced,
            ESO_NOW - minutes * MINUTE,
        ));
    }
    view.unfiltered_count = 64;
    view.selected = Some(failing_external_secret());
    view.frozen = true;
    view
}

/// The KPIs of the ESO view.
pub fn eso_kpis() -> EsoKpis {
    EsoKpis {
        failing: 1,
        failing_since: Some(CACHE_AT),
        synced: 61,
        total: 64,
        oldest_success: Some(OldestSuccess {
            key: failing_external_secret(),
            at: LAST_SUCCESS_AT,
        }),
        stores_in_error: 1,
        stores_total: 3,
    }
}

/// The segments of the "État des ExternalSecrets" bar.
pub fn eso_segments() -> EsoSegments {
    EsoSegments {
        failing: 1,
        late: 2,
        synced: 61,
        unknown: 0,
    }
}

/// The local history of the ESO view over the last 24 hours (one bucket per hour):
/// about 60 syncs per hour, the app closed from 03:00 to 05:40, the failure window
/// from 18:31 to now with a few failed syncs, and the current hour covered for 47
/// minutes.
pub fn eso_syncs_series() -> OverviewSeries {
    let range = OverviewRange::Day;
    let buckets = range
        .bucket_starts(ESO_NOW)
        .into_iter()
        .enumerate()
        .map(|(index, start)| {
            let mut bucket = OverviewBucket {
                start,
                covered: HOUR,
                syncs_succeeded: 58 + u32::try_from(index % 5).unwrap_or(0),
                ..OverviewBucket::default()
            };
            let hour_of_day = (start / HOUR).rem_euclid(24);
            match hour_of_day {
                3 | 4 => {
                    bucket.covered = 0;
                    bucket.syncs_succeeded = 0;
                }
                5 => {
                    bucket.covered = 20 * MINUTE;
                    bucket.syncs_succeeded = 19;
                }
                18 => {
                    bucket.external_secrets_failing_ms = 29 * MINUTE;
                    bucket.syncs_succeeded = 55;
                    bucket.syncs_failed = 2;
                }
                19 | 20 => {
                    bucket.external_secrets_failing_ms = HOUR;
                    bucket.syncs_succeeded = 57;
                    bucket.syncs_failed = 4;
                }
                _ => {}
            }
            if start == range.bucket_start(ESO_NOW) {
                bucket.covered = ESO_NOW - start;
                bucket.external_secrets_failing_ms = ESO_NOW - start;
                bucket.syncs_succeeded = 44;
                bucket.syncs_failed = 3;
            }
            bucket
        })
        .collect::<Vec<_>>();
    OverviewSeries {
        range,
        bucket_ms: range.bucket_ms(),
        at: ESO_NOW,
        collecting_since: buckets.first().map(|bucket| bucket.start - 3 * 24 * HOUR),
        buckets,
    }
}

/// The same history on a first launch: it starts at 19:05.
pub fn eso_syncs_first_launch() -> OverviewSeries {
    let since = CACHE_AT + 34 * MINUTE;
    let mut series = eso_syncs_series();
    series.collecting_since = Some(since);
    for bucket in &mut series.buckets {
        let end = bucket.start + HOUR;
        if end <= since {
            *bucket = OverviewBucket {
                start: bucket.start,
                ..OverviewBucket::default()
            };
        } else if bucket.start < since {
            bucket.covered = end - since;
            bucket.syncs_succeeded = 30;
        }
    }
    series
}

/// A chain node with the fixture defaults (live, certain, no message).
/// The 24 h history of the 64 ExternalSecrets of the ESO view (the "24 h" column),
/// with the same coverage as [`eso_syncs_series`]: the app closed from 03:00 to 05:40.
/// The failing one fails since 18:31 and synced every hour before; the two late ones
/// stopped syncing 3 h 12 ago; the others sync every hour, a quarter of them every 15
/// minutes; two had a short failure in the morning.
pub fn eso_history() -> EsoHistory {
    let series = eso_syncs_series();
    let covered_ms: Vec<i64> = series.buckets.iter().map(|bucket| bucket.covered).collect();
    let first_hour = series.buckets.first().map_or(0, |bucket| bucket.start);
    let view = eso_external_secrets();
    let mut rows: Vec<EsoHistoryRow> = view
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| EsoHistoryRow {
            key: row.key.clone(),
            hours: (0..ESO_HISTORY_HOURS)
                .map(|hour| {
                    fixture_hour(
                        row,
                        index,
                        first_hour + hour as i64 * HOUR,
                        &covered_ms[hour],
                    )
                })
                .collect(),
        })
        .collect();
    rows.sort_by(|left, right| left.key.cmp(&right.key));
    EsoHistory {
        at: ESO_NOW,
        first_hour,
        covered_ms,
        collecting_since: series.collecting_since,
        rows,
    }
}

/// One hour of one ExternalSecret of [`eso_history`].
fn fixture_hour(
    row: &ExternalSecretRow,
    index: usize,
    start: UnixMillis,
    covered: &i64,
) -> EsoHour {
    let end = (start + HOUR).min(ESO_NOW);
    let overlap = |from: UnixMillis, to: UnixMillis| (to.min(end) - from.max(start)).max(0);
    let last_success = row.last_success_at.unwrap_or(0);
    let mut hour = EsoHour::default();
    if *covered == 0 {
        return hour;
    }
    let per_hour = if index % 4 == 1 { 4 } else { 1 };
    let syncing = match row.state {
        EsoSyncState::Failing | EsoSyncState::Late => start < last_success,
        _ => true,
    };
    if syncing {
        hour.succeeded = if *covered < HOUR { 1 } else { per_hour };
    }
    if let Some(since) = row.failing_since {
        hour.failing_ms = overlap(since, ESO_NOW);
    }
    // Two short failures in the morning, synced again since.
    let hour_of_day = (start / HOUR).rem_euclid(24);
    if index == 7 && hour_of_day == 9 {
        hour.failing_ms = 48 * MINUTE;
    }
    if index == 20 && hour_of_day == 14 {
        hour.failing_ms = 12 * MINUTE;
    }
    hour
}

fn chain_node(id: NodeId, object: ObjectKey, role: NodeRole, reason: Code) -> ChainNode {
    ChainNode {
        id,
        object,
        owner_kind: None,
        role,
        certainty: Certainty::Certain,
        reason,
        rule: None,
        params: Params::new(),
        raw_message: None,
        condition_reason: None,
        message_at: None,
        freshness: Freshness::Live,
        undecoded_version: None,
        group: None,
    }
}

/// Parameters from pairs.
fn params(pairs: &[(&str, &str)]) -> Params {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect()
}

/// An edge without key or container.
fn edge(from: NodeId, to: NodeId, code: Code) -> ChainEdge {
    ChainEdge {
        from,
        to,
        code,
        key: None,
        container: None,
        optional: false,
    }
}

/// An edge `secretKeyRef` reading `key` from container `api`.
fn key_ref(from: NodeId, to: NodeId, key: &str) -> ChainEdge {
    ChainEdge {
        key: Some(key.to_string()),
        container: Some("api".to_string()),
        ..edge(from, to, Code::EdgeSecretKeyRef)
    }
}

/// The store in error, cause of the S1 chains.
fn failing_store_node(id: NodeId) -> ChainNode {
    ChainNode {
        rule: Some(Code::RuleStoreNotReady),
        raw_message: Some(STORE_MESSAGE.to_string()),
        condition_reason: Some(STORE_REASON.to_string()),
        message_at: Some(CACHE_AT),
        ..chain_node(
            id,
            ObjectKey::namespaced(Kind::SecretStore, ESO_NAMESPACE, FAILING_STORE),
            NodeRole::Cause,
            Code::ReasonStoreNotReady,
        )
    }
}

/// The failing ExternalSecret node.
fn failing_external_secret_node(id: NodeId, role: NodeRole) -> ChainNode {
    ChainNode {
        raw_message: Some(EXTERNAL_SECRET_MESSAGE.to_string()),
        condition_reason: Some(EXTERNAL_SECRET_REASON.to_string()),
        message_at: Some(CACHE_AT),
        ..chain_node(id, failing_external_secret(), role, Code::ReasonSyncFailed)
    }
}

/// The chain of the ESO view: started from the failing ExternalSecret, the store in
/// error on top.
pub fn s1_external_secret_chain() -> ChainDocument {
    let secret = ObjectKey::namespaced(Kind::Secret, ESO_NAMESPACE, FAILING_EXTERNAL_SECRET);
    ChainDocument {
        schema_version: CHAIN_SCHEMA_VERSION,
        start: failing_external_secret(),
        computed_at: ESO_NOW,
        outcome: ChainOutcome::Anomaly,
        nodes: vec![
            failing_store_node(0),
            ChainNode {
                rule: Some(Code::RuleExternalSecretFailing),
                ..failing_external_secret_node(1, NodeRole::Start)
            },
            chain_node(2, secret, NodeRole::Link, Code::ReasonHealthy),
        ],
        edges: vec![
            edge(1, 0, Code::EdgeReadsFromStore),
            edge(1, 2, Code::EdgeWrites),
        ],
        tracks: vec![ChainTrack {
            id: 0,
            rule: Code::RuleStoreNotReady,
            severity: TrackSeverity::Error,
            certainty: Certainty::Certain,
            dated: false,
            nodes: vec![0, 1],
        }],
        groups: Vec::new(),
        fixes: vec![Fix {
            track: 0,
            code: Code::FixInspectStore,
            params: params(&[
                ("store", FAILING_STORE),
                ("store_kind", "SecretStore"),
                ("namespace", ESO_NAMESPACE),
            ]),
        }],
        label: GlobalLabel {
            all_live: true,
            based_on: None,
            conclusion_updated_at: None,
        },
    }
}

/// The S1 chain from a Pod: store (Cause racine), ExternalSecret,
/// Secret without the key `password`, three sibling Pods with the start one, and one
/// other lead (an imagePullSecret warning).
pub fn s1_pod_chain() -> ChainDocument {
    let pod = |name: &str| ObjectKey::namespaced(Kind::Pod, ESO_NAMESPACE, name);
    let failing_pod = |id: NodeId, name: &str, role: NodeRole| ChainNode {
        params: params(&[("container", "api")]),
        raw_message: Some(S1_KUBELET_MESSAGE.to_string()),
        condition_reason: Some(POD_REASON.to_string()),
        group: Some(0),
        ..chain_node(id, pod(name), role, Code::ReasonCreateContainerConfigError)
    };
    let secret = ObjectKey::namespaced(Kind::Secret, ESO_NAMESPACE, FAILING_EXTERNAL_SECRET);
    let registry = ObjectKey::namespaced(Kind::Secret, ESO_NAMESPACE, "regcred");
    ChainDocument {
        schema_version: CHAIN_SCHEMA_VERSION,
        start: pod(S1_START_POD),
        computed_at: ESO_NOW,
        outcome: ChainOutcome::Anomaly,
        nodes: vec![
            failing_store_node(0),
            failing_external_secret_node(1, NodeRole::Link),
            ChainNode {
                rule: Some(Code::RuleKeyMissingSyncFailed),
                params: params(&[("key", "password"), ("container", "api")]),
                ..chain_node(2, secret, NodeRole::Link, Code::ReasonKeyAbsent)
            },
            failing_pod(3, S1_START_POD, NodeRole::Start),
            failing_pod(4, "checkout-api-7f9c4d-m4q7r", NodeRole::Link),
            failing_pod(5, "checkout-api-7f9c4d-z9p2l", NodeRole::Link),
            ChainNode {
                rule: Some(Code::RuleImagePullSecret),
                ..chain_node(6, registry, NodeRole::Cause, Code::ReasonHealthy)
            },
        ],
        edges: vec![
            key_ref(3, 2, "user"),
            key_ref(3, 2, "password"),
            key_ref(4, 2, "password"),
            key_ref(5, 2, "password"),
            edge(1, 0, Code::EdgeReadsFromStore),
            edge(1, 2, Code::EdgeWrites),
            edge(3, 6, Code::EdgeImagePull),
        ],
        tracks: vec![
            ChainTrack {
                id: 0,
                rule: Code::RuleKeyMissingSyncFailed,
                severity: TrackSeverity::Error,
                certainty: Certainty::Certain,
                dated: false,
                nodes: vec![0, 1, 2, 3],
            },
            ChainTrack {
                id: 1,
                rule: Code::RuleImagePullSecret,
                severity: TrackSeverity::Warning,
                certainty: Certainty::Certain,
                dated: false,
                nodes: vec![6, 3],
            },
        ],
        groups: vec![SiblingGroup {
            id: 0,
            members: vec![3, 4, 5],
            counts: vec![StatusCount {
                status: "CreateContainerConfigError".to_string(),
                count: 3,
            }],
        }],
        fixes: vec![Fix {
            track: 0,
            code: Code::FixInspectStore,
            params: params(&[
                ("store", FAILING_STORE),
                ("store_kind", "SecretStore"),
                ("namespace", ESO_NAMESPACE),
            ]),
        }],
        label: GlobalLabel {
            all_live: true,
            based_on: None,
            conclusion_updated_at: None,
        },
    }
}

/// [`s1_pod_chain`] of a Pod whose Secret does not exist, and that no ExternalSecret writes.
pub fn absent_secret_chain() -> ChainDocument {
    let mut chain = s1_pod_chain();
    chain.nodes.retain(|node| node.id >= 2);
    chain.nodes[0] = ChainNode {
        rule: Some(Code::RuleSecretMissing),
        role: NodeRole::Cause,
        reason: Code::ReasonObjectAbsent,
        freshness: Freshness::Absent {
            proof: kd_api::freshness::AbsenceProof::LiveList { at: ESO_NOW },
        },
        params: Params::new(),
        ..chain.nodes[0].clone()
    };
    chain.edges.retain(|edge| edge.from != 1);
    chain.tracks[0].rule = Code::RuleSecretMissing;
    chain.tracks[0].nodes = vec![2, 3];
    chain.fixes.clear();
    chain
}

/// The chain of a Pod that is its own cause: `reason` with `params`, and nothing it reads is
/// wrong.
pub fn own_cause_chain(
    reason: Code,
    severity: TrackSeverity,
    pairs: &[(&str, &str)],
) -> ChainDocument {
    let mut chain = s1_pod_chain();
    chain.nodes.retain(|node| node.id == 3);
    chain.nodes[0] = ChainNode {
        reason,
        rule: Some(Code::RuleCauseUntracked),
        params: params(pairs),
        raw_message: None,
        condition_reason: None,
        group: None,
        ..chain.nodes[0].clone()
    };
    chain.edges.clear();
    chain.groups.clear();
    chain.fixes.clear();
    chain.tracks.truncate(1);
    chain.tracks[0].rule = Code::RuleCauseUntracked;
    chain.tracks[0].severity = severity;
    chain.tracks[0].nodes = vec![3];
    chain
}

/// A healthy ExternalSecret: no anomaly in the tracked objects.
pub fn healthy_external_secret_chain() -> ChainDocument {
    let key = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "payments-secret-02");
    ChainDocument {
        schema_version: CHAIN_SCHEMA_VERSION,
        start: key.clone(),
        computed_at: ESO_NOW,
        outcome: ChainOutcome::NoAnomaly,
        nodes: vec![
            chain_node(0, key, NodeRole::Start, Code::ReasonSynced),
            chain_node(
                1,
                ObjectKey::namespaced(Kind::SecretStore, "payments", "vault-prod"),
                NodeRole::Link,
                Code::ReasonStoreReady,
            ),
        ],
        edges: vec![edge(0, 1, Code::EdgeReadsFromStore)],
        tracks: Vec::new(),
        groups: Vec::new(),
        fixes: Vec::new(),
        label: GlobalLabel {
            all_live: true,
            based_on: None,
            conclusion_updated_at: None,
        },
    }
}

/// The host data of the ESO view: KPIs, segments, the 24 h history and the chain of the
/// failing ExternalSecret.
pub fn eso_data() -> HostData {
    HostData {
        chain: Some(Box::new(s1_external_secret_chain())),
        eso_kpis: Some(eso_kpis()),
        eso_segments: Some(eso_segments()),
        overview_series: Some(Box::new(eso_syncs_series())),
        eso_history: Some(Box::new(eso_history())),
        ..HostData::default()
    }
}

/// The host status of the ESO view: every list loaded, the host live.
pub fn eso_status() -> HostStatus {
    HostStatus {
        status_gen: 9,
        now: ESO_NOW,
        phase: HostPhase::Live,
        connection: healthy_connection(),
        lists: vec![
            ListProgress {
                kind: Kind::ExternalSecret,
                namespace: None,
                received: 64,
                expected: 64,
                done: true,
            },
            ListProgress {
                kind: Kind::Pod,
                namespace: None,
                received: 21,
                expected: 21,
                done: true,
            },
        ],
        ..HostStatus::default()
    }
}

/// The whole ESO view fixture (screens 3 and 4), with the chain of the failing
/// ExternalSecret (its drawer on the Why tab: [`eso_ui`]) and the twelve fixture
/// contexts.
pub fn eso_view() -> Fixture {
    let mut pods = screen_two_pods_at(ESO_NOW);
    pods.sections.clear();
    let mut fixture = Fixture::new(pods, eso_external_secrets(), eso_status(), ESO_NOW);
    fixture.contexts = fixture_contexts(ESO_NOW);
    fixture.kubeconfig = fixture_kubeconfig();
    fixture.data = eso_data();
    fixture
}

/// The UI state of the ESO view: its screen, the drawer of the failing ExternalSecret
/// on its Why tab, its chain asked for.
pub fn eso_ui() -> UiState {
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        sidebar_cursor: Screen::ExternalSecrets.into(),
        ..detail_ui(failing_external_secret(), DetailTab::Why)
    };
    ui.chain.start = Some(failing_external_secret());
    ui.chain.request_sent = true;
    ui
}

// ------------------------------------------------------------------ multi-track and S4 chains

/// The start Pod of the multi-track chain.
pub const MULTI_START_POD: &str = "checkout-5c7d9b8f4-h2x7m";

/// A kubelet message far longer than six lines of the raw box, with an ARN and a path
/// that have no space to break at (rule R1).
pub const LONG_RAW_MESSAGE: &str = "Error: couldn't find key api-token in Secret \
payments/gateway-credentials, mounted from arn:aws:secretsmanager:eu-west-1:123456789012:\
secret:payments/gateway-credentials-AbCdEf through /var/lib/kubelet/pods/\
6f1c2a4e-9b7d-4e3f-a1c2-8d9e0f1a2b3c/volumes/kubernetes.io~secret/gateway-credentials; \
the container checkout will not start until the key exists or the reference is made optional";

/// The multi-track chain (the testkit dataset's `multi_track_pod`): the main track says the
/// ExternalSecret does not map the key `api-token` (error); the other lead is the
/// registry Secret `regcred` (warning); a probable 403 lead comes last; the ConfigMap
/// is healthy. The start Pod has a sibling and a long raw message (rule R1).
pub fn multi_track_pod_chain() -> ChainDocument {
    let pod = |name: &str| ObjectKey::namespaced(Kind::Pod, "payments", name);
    let failing_pod = |id: NodeId, name: &str, role: NodeRole| ChainNode {
        params: params(&[("container", "checkout")]),
        raw_message: Some(LONG_RAW_MESSAGE.to_string()),
        condition_reason: Some(POD_REASON.to_string()),
        message_at: Some(ESO_NOW - 4 * MINUTE),
        group: Some(0),
        ..chain_node(id, pod(name), role, Code::ReasonCreateContainerConfigError)
    };
    let secret = ObjectKey::namespaced(Kind::Secret, "payments", "gateway-credentials");
    ChainDocument {
        schema_version: CHAIN_SCHEMA_VERSION,
        start: pod(MULTI_START_POD),
        computed_at: ESO_NOW,
        outcome: ChainOutcome::Anomaly,
        nodes: vec![
            ChainNode {
                rule: Some(Code::RuleKeyUnmapped),
                params: params(&[("key", "api-token")]),
                condition_reason: Some("SecretSynced".to_string()),
                ..chain_node(
                    0,
                    ObjectKey::namespaced(Kind::ExternalSecret, "payments", "gateway-credentials"),
                    NodeRole::Cause,
                    Code::ReasonSynced,
                )
            },
            ChainNode {
                params: params(&[("key", "api-token"), ("container", "checkout")]),
                ..chain_node(1, secret, NodeRole::Link, Code::ReasonKeyAbsent)
            },
            failing_pod(2, MULTI_START_POD, NodeRole::Start),
            failing_pod(3, "checkout-5c7d9b8f4-q9v4n", NodeRole::Link),
            ChainNode {
                rule: Some(Code::RuleImagePullSecret),
                ..chain_node(
                    4,
                    ObjectKey::namespaced(Kind::Secret, "payments", "regcred"),
                    NodeRole::Cause,
                    Code::ReasonHealthy,
                )
            },
            chain_node(
                5,
                ObjectKey::namespaced(Kind::ConfigMap, "payments", "checkout-config"),
                NodeRole::Link,
                Code::ReasonHealthy,
            ),
            ChainNode {
                rule: Some(Code::RuleLinkForbidden),
                certainty: Certainty::Probable,
                params: params(&[("verb", "get"), ("resource", "secretstores")]),
                freshness: Freshness::Forbidden { at: ESO_NOW },
                ..chain_node(
                    6,
                    ObjectKey::namespaced(Kind::SecretStore, "payments", "vault-backend"),
                    NodeRole::Cause,
                    Code::ReasonObjectForbidden,
                )
            },
        ],
        edges: vec![
            edge(0, 1, Code::EdgeWrites),
            key_ref(2, 1, "api-token"),
            key_ref(3, 1, "api-token"),
            edge(2, 4, Code::EdgeImagePull),
            edge(2, 5, Code::EdgeEnvFrom),
            edge(0, 6, Code::EdgeReadsFromStore),
        ],
        tracks: vec![
            ChainTrack {
                id: 0,
                rule: Code::RuleKeyUnmapped,
                severity: TrackSeverity::Error,
                certainty: Certainty::Certain,
                dated: false,
                nodes: vec![0, 1, 2],
            },
            ChainTrack {
                id: 1,
                rule: Code::RuleImagePullSecret,
                severity: TrackSeverity::Warning,
                certainty: Certainty::Certain,
                dated: false,
                nodes: vec![4, 2],
            },
            ChainTrack {
                id: 2,
                rule: Code::RuleLinkForbidden,
                severity: TrackSeverity::Warning,
                certainty: Certainty::Probable,
                dated: false,
                nodes: vec![6, 0, 1, 2],
            },
        ],
        groups: vec![SiblingGroup {
            id: 0,
            members: vec![2, 3],
            counts: vec![StatusCount {
                status: POD_REASON.to_string(),
                count: 2,
            }],
        }],
        fixes: Vec::new(),
        label: GlobalLabel {
            all_live: true,
            based_on: None,
            conclusion_updated_at: None,
        },
    }
}

/// The S4 chain (the testkit dataset's `s4_pod`): the Pod is Ready, its Secret is stale
/// because the ExternalSecret no longer syncs (one warning track).
pub fn s4_pod_chain() -> ChainDocument {
    let start = ObjectKey::namespaced(Kind::Pod, "payments", "worker-6b8d5f7c9-m4p7z");
    let external_secret = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "session-keys");
    ChainDocument {
        schema_version: CHAIN_SCHEMA_VERSION,
        start: start.clone(),
        computed_at: ESO_NOW,
        outcome: ChainOutcome::Anomaly,
        nodes: vec![
            ChainNode {
                raw_message: Some("unable to access vault: permission denied".to_string()),
                condition_reason: Some("InvalidProviderConfig".to_string()),
                message_at: Some(CACHE_AT),
                ..chain_node(
                    0,
                    ObjectKey::namespaced(Kind::SecretStore, "payments", "vault-backend"),
                    NodeRole::Cause,
                    Code::ReasonStoreNotReady,
                )
            },
            ChainNode {
                raw_message: Some(EXTERNAL_SECRET_MESSAGE.to_string()),
                condition_reason: Some(EXTERNAL_SECRET_REASON.to_string()),
                message_at: Some(CACHE_AT),
                ..chain_node(1, external_secret, NodeRole::Link, Code::ReasonSyncFailed)
            },
            ChainNode {
                rule: Some(Code::RuleSecretStale),
                ..chain_node(
                    2,
                    ObjectKey::namespaced(Kind::Secret, "payments", "session-keys"),
                    NodeRole::Link,
                    Code::ReasonHealthy,
                )
            },
            chain_node(3, start, NodeRole::Start, Code::ReasonHealthy),
        ],
        edges: vec![
            edge(1, 0, Code::EdgeReadsFromStore),
            edge(1, 2, Code::EdgeWrites),
            key_ref(3, 2, "signing-key"),
        ],
        tracks: vec![ChainTrack {
            id: 0,
            rule: Code::RuleSecretStale,
            severity: TrackSeverity::Warning,
            certainty: Certainty::Certain,
            dated: false,
            nodes: vec![0, 1, 2, 3],
        }],
        groups: Vec::new(),
        fixes: Vec::new(),
        label: GlobalLabel {
            all_live: true,
            based_on: None,
            conclusion_updated_at: None,
        },
    }
}

/// The UI state of a chain opened with `w` on the Pods screen, on `start`: the drawer
/// of the Pod on its Why tab.
pub fn pod_chain_ui(start: &ObjectKey) -> UiState {
    let mut ui = detail_ui(start.clone(), DetailTab::Why);
    ui.chain.start = Some(start.clone());
    ui.chain.request_sent = true;
    ui
}

/// The Pods and ExternalSecrets views at the clock of the chain fixtures
/// ([`ESO_NOW`]), with `chain` received.
pub fn screen_two_with_chain(chain: ChainDocument) -> Fixture {
    let mut fixture = eso_view();
    fixture.data.chain = Some(Box::new(chain));
    fixture
}

// ------------------------------------------------------------------ detail view

/// The namespace of the detail fixtures.
pub const DETAIL_NAMESPACE: &str = "payments";

/// The Pod of the detail fixtures: an init container that completed, a native sidecar
/// that runs, and an app container in CrashLoopBackOff after 4 restarts.
pub const DETAIL_POD: &str = "api-7d9f8c6b5-x2k8q";

/// The app container of [`DETAIL_POD`] (the default log container).
pub const DETAIL_APP_CONTAINER: &str = "app";

/// The kubelet message of the app container.
pub const DETAIL_BACKOFF_MESSAGE: &str = "back-off 5m0s restarting failed container=app";

/// The key of [`DETAIL_POD`].
pub fn detail_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, DETAIL_NAMESPACE, DETAIL_POD)
}

fn condition(kind: &str, status: ConditionState, reason: Option<&str>) -> ConditionView {
    ConditionView {
        condition_type: kind.to_string(),
        status,
        reason: reason.map(str::to_string),
        message: reason.map(|_| "containers with unready status: [app]".to_string()),
        last_transition_at: Some(NOW - 42 * MINUTE),
    }
}

fn metadata() -> MetadataView {
    MetadataView {
        created_at: NOW - 3 * 60 * MINUTE,
        deleting_at: None,
        labels: vec![
            ("app".to_string(), "api".to_string()),
            ("pod-template-hash".to_string(), "7d9f8c6b5".to_string()),
        ],
        annotations: vec![],
        owner: Some(OwnerView {
            kind: "ReplicaSet".to_string(),
            name: "api-7d9f8c6b5".to_string(),
        }),
    }
}

fn header(kind: Kind, name: &str, status: DetailStatus) -> DetailHeader {
    DetailHeader {
        kind,
        namespace: Some(DETAIL_NAMESPACE.to_string()),
        name: name.to_string(),
        status,
        freshness: Freshness::Live,
    }
}

/// The detail of [`DETAIL_POD`].
pub fn pod_detail() -> DetailView {
    let containers = vec![
        ContainerView {
            name: "migrate".to_string(),
            role: ContainerRole::Init,
            ready: false,
            started: Some(false),
            restart_count: 0,
            state: ContainerStateView::Terminated {
                reason: Some("Completed".to_string()),
                exit_code: 0,
                signal: 0,
            },
            last_terminated: None,
            previous_by_default: false,
            image: Some("registry.example.io/payments/api-migrate:2.14.3".to_string()),
            ports: Vec::new(),
            meters: Default::default(),
        },
        ContainerView {
            name: "envoy".to_string(),
            role: ContainerRole::Sidecar,
            ready: true,
            started: Some(true),
            restart_count: 0,
            state: ContainerStateView::Running,
            last_terminated: None,
            previous_by_default: false,
            image: Some("envoyproxy/envoy:v1.31.2".to_string()),
            ports: Vec::new(),
            meters: usage::asked("envoy"),
        },
        ContainerView {
            name: DETAIL_APP_CONTAINER.to_string(),
            role: ContainerRole::Regular,
            ready: false,
            started: Some(false),
            restart_count: 4,
            state: ContainerStateView::Waiting {
                reason: Some("CrashLoopBackOff".to_string()),
                message: Some(DETAIL_BACKOFF_MESSAGE.to_string()),
            },
            last_terminated: Some(LastTerminatedView {
                reason: Some("Error".to_string()),
                exit_code: 1,
                finished_at: Some(NOW - 2 * MINUTE),
            }),
            previous_by_default: true,
            image: Some("registry.example.io/payments/api:2.14.3".to_string()),
            ports: vec![kd_api::detail::PortView {
                name: Some("http".to_string()),
                port: 8080,
                target_port: None,
                protocol: "TCP".to_string(),
                node_port: None,
                container: None,
            }],
            meters: usage::asked(DETAIL_APP_CONTAINER),
        },
    ];
    DetailView {
        key: detail_pod(),
        presence: DetailPresence::Present,
        header: header(
            Kind::Pod,
            DETAIL_POD,
            DetailStatus::Pod {
                status: "CrashLoopBackOff".to_string(),
                severity: Severity::Failing,
                ready: ReadyCount { ready: 1, total: 2 },
                restarts: 4,
            },
        ),
        metadata: metadata(),
        summary: DetailSummary::Pod(PodSummary {
            phase: Some("Running".to_string()),
            reason: None,
            node: Some("ip-10-0-3-17.eu-west-1.compute.internal".to_string()),
            conditions: vec![
                condition("Initialized", ConditionState::True, None),
                condition("Ready", ConditionState::False, Some("ContainersNotReady")),
            ],
            containers,
            default_container: Some(DETAIL_APP_CONTAINER.to_string()),
            references: vec![
                PodReference {
                    kind: Kind::Secret,
                    name: "db-credentials".to_string(),
                    produced_by: Some("db-credentials".to_string()),
                },
                PodReference {
                    kind: Kind::ConfigMap,
                    name: "api-config".to_string(),
                    produced_by: None,
                },
            ],
            service_account: Some("api".to_string()),
            meters: Default::default(),
            crash_loop_until: None,
        }),
        events: vec![
            DetailEvent {
                event_type: DetailEventType::Warning,
                reason: Some("BackOff".to_string()),
                message: Some("Back-off restarting failed container app in pod".to_string()),
                count: 17,
                first_at: Some(NOW - 40 * MINUTE),
                last_at: Some(NOW - MINUTE),
            },
            DetailEvent {
                event_type: DetailEventType::Normal,
                reason: Some("Pulled".to_string()),
                message: Some("Container image \"registry/api:1.42\" already present".to_string()),
                count: 5,
                first_at: Some(NOW - 41 * MINUTE),
                last_at: Some(NOW - 2 * MINUTE),
            },
        ],
        events_read: EventsRead::Done,
        tabs: DetailTab::for_kind(Kind::Pod),
        computed_at: NOW,
    }
}

/// The detail of the failing ExternalSecret of the ESO fixtures.
pub fn external_secret_detail() -> DetailView {
    let key = ObjectKey::namespaced(Kind::ExternalSecret, DETAIL_NAMESPACE, "db-credentials");
    DetailView {
        key,
        presence: DetailPresence::Present,
        header: DetailHeader {
            freshness: Freshness::Cache { at: CACHE_AT },
            ..header(
                Kind::ExternalSecret,
                "db-credentials",
                DetailStatus::ExternalSecret {
                    state: EsoSyncState::Failing,
                },
            )
        },
        metadata: MetadataView {
            owner: None,
            ..metadata()
        },
        summary: DetailSummary::ExternalSecret(ExternalSecretSummary {
            conditions: vec![ConditionView {
                condition_type: "Ready".to_string(),
                status: ConditionState::False,
                reason: Some(EXTERNAL_SECRET_REASON.to_string()),
                message: Some(EXTERNAL_SECRET_MESSAGE.to_string()),
                last_transition_at: Some(LAST_SUCCESS_AT),
            }],
            store: Some(StoreRefRow {
                kind: "SecretStore".to_string(),
                name: "vault-backend".to_string(),
            }),
            target_secret: "db-credentials".to_string(),
            refresh_interval_ms: Some(60 * MINUTE),
            refresh_time: Some(LAST_SUCCESS_AT),
            data_keys: vec!["username".to_string(), "password".to_string()],
            has_data_from: false,
            has_template: true,
            consumers: vec![DETAIL_POD.to_string()],
            consumer_count: 1,
        }),
        events: Vec::new(),
        events_read: EventsRead::Done,
        tabs: DetailTab::for_kind(Kind::ExternalSecret),
        computed_at: NOW,
    }
}

/// The detail of a Secret with these keys (names only).
pub fn secret_detail(keys: KeyList) -> DetailView {
    let key = ObjectKey::namespaced(Kind::Secret, DETAIL_NAMESPACE, "db-credentials");
    DetailView {
        key,
        presence: DetailPresence::Present,
        header: header(Kind::Secret, "db-credentials", DetailStatus::None),
        metadata: MetadataView {
            owner: Some(OwnerView {
                kind: "ExternalSecret".to_string(),
                name: "db-credentials".to_string(),
            }),
            ..metadata()
        },
        summary: DetailSummary::Keys(KeysSummary { keys }),
        events: Vec::new(),
        events_read: EventsRead::Done,
        tabs: DetailTab::for_kind(Kind::Secret),
        computed_at: NOW,
    }
}

/// The detail of a SecretStore whose `Ready` condition is false.
pub fn store_detail() -> DetailView {
    let key = ObjectKey::namespaced(Kind::SecretStore, DETAIL_NAMESPACE, "vault-backend");
    DetailView {
        key,
        presence: DetailPresence::Present,
        header: header(
            Kind::SecretStore,
            "vault-backend",
            DetailStatus::Store {
                ready: ConditionState::False,
            },
        ),
        metadata: MetadataView {
            owner: None,
            ..metadata()
        },
        summary: DetailSummary::Store(StoreSummary {
            conditions: vec![ConditionView {
                condition_type: "Ready".to_string(),
                status: ConditionState::False,
                reason: Some(STORE_REASON.to_string()),
                message: Some(STORE_MESSAGE.to_string()),
                last_transition_at: Some(LAST_SUCCESS_AT),
            }],
            provider: Some("vault".to_string()),
            readers: std::iter::once("db-credentials".to_string())
                .chain((0..19).map(|index| format!("db-{index}")))
                .map(|name| ObjectKey::namespaced(Kind::ExternalSecret, DETAIL_NAMESPACE, &name))
                .collect(),
            reader_count: 25,
        }),
        events: Vec::new(),
        events_read: EventsRead::Done,
        tabs: DetailTab::for_kind(Kind::SecretStore),
        computed_at: NOW,
    }
}

/// `count` synthetic log lines, one second apart, ending at [`NOW`]; every 7th line is
/// an error.
pub fn log_lines(count: u64) -> Vec<LogLine> {
    (1..=count)
        .map(|seq| {
            let text = if seq % 7 == 0 {
                format!("ERROR payment {seq} failed: upstream timeout after 30s")
            } else {
                format!("INFO  GET /api/v1/orders/{seq} 200 {}ms", seq % 90 + 3)
            };
            let seconds = i64::try_from(count - seq).unwrap_or(0);
            LogLine {
                seq,
                at: Some(NOW - seconds * 1_000),
                text,
                truncated: false,
                pod: None,
            }
        })
        .collect()
}

/// The screen 2 fixture with `detail` received from the core.
pub fn detail_fixture(detail: DetailView) -> Fixture {
    let mut fixture = screen_two();
    fixture.data.protected.note_detail(Some(&detail));
    fixture.data.detail = Some(Box::new(detail));
    fixture
}

/// Puts a log session of the app container of [`DETAIL_POD`] in `fixture`: its state,
/// then `lines`.
pub fn with_logs(fixture: &Fixture, state: LogState, lines: Vec<LogLine>) {
    let target = LogTarget {
        object: detail_pod(),
        container: DETAIL_APP_CONTAINER.to_string(),
        previous: true,
    };
    let mut buffer = fixture.data.logs.write();
    buffer.apply_lines(1, &target, lines, 0);
    buffer.apply_state(1, &target, state);
}

/// The UI state of the detail of `key` on `tab`, opened from the Pods table. On the
/// Logs tab the session of the app container is open (follow on). The object fails,
/// as the objects of the detail fixtures do (a CrashLoop Pod, a failing
/// ExternalSecret): the reducer offers its Why tab where its kind has one; a render
/// reads the data.
pub fn detail_ui(key: ObjectKey, tab: DetailTab) -> UiState {
    let mut detail = DetailUi::new(key, tab, Region::Table);
    detail.failing = true;
    if tab == DetailTab::Logs {
        detail.logs.container = Some(DETAIL_APP_CONTAINER.to_string());
        detail.logs.previous = true;
    }
    if tab == DetailTab::Yaml {
        detail.yaml_requested = true;
    }
    UiState {
        focus: Region::Detail,
        detail: Some(detail),
        ..UiState::default()
    }
}

// ------------------------------------------------------------------ Argo CD, cert-manager

/// A summary line of a detail.
fn summary_field(label: &str, value: &str) -> kd_api::resources::SummaryField {
    kd_api::resources::SummaryField {
        label: label.to_string(),
        value: value.to_string(),
    }
}

/// An Argo CD Application of the fixtures (namespace `argocd`).
pub fn argo_app(name: &str) -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::argo::applications()),
        "argocd",
        name,
    )
}

/// The health message of the Deployment of [`argo_degraded_fields`].
pub const ARGO_DEPLOYMENT_MESSAGE: &str =
    "Deployment \"payments-api\" exceeded its progress deadline";

/// The summary lines of a degraded Application, as the Argo CD hooks of kd-core write
/// them: its Deployment degraded (with its message), a ConfigMap and a Service that
/// drift, a Job degraded, two more resources counted only, the failed last sync and
/// its `SyncError`.
pub fn argo_degraded_fields() -> Vec<kd_api::resources::SummaryField> {
    use kd_api::resources::argo::fields;
    vec![
        summary_field(fields::PROJECT, "payments"),
        summary_field(fields::DESTINATION, "in-cluster / payments"),
        summary_field(
            fields::SOURCE,
            "https://git.example.com/apps.git · payments/api @ main",
        ),
        summary_field(fields::SYNC, "Synced"),
        summary_field(fields::REVISION, "e181967"),
        summary_field(fields::HEALTH, "Degraded"),
        summary_field(fields::HEALTH_MESSAGE, ARGO_DEPLOYMENT_MESSAGE),
        summary_field(fields::AUTO_SYNC, "automated (prune, selfHeal)"),
        summary_field(fields::OPERATION, "Failed"),
        summary_field(
            fields::OPERATION_MESSAGE,
            "one or more synchronization tasks completed unsuccessfully",
        ),
        summary_field(fields::OPERATION_FINISHED, "2026-11-14T08:20:00Z"),
        summary_field(
            fields::CONDITION,
            "SyncError : Failed sync attempt to main: one or more synchronization tasks completed unsuccessfully",
        ),
        summary_field(
            fields::RESOURCE,
            &format!("Deployment payments/payments-api · Degraded : {ARGO_DEPLOYMENT_MESSAGE}"),
        ),
        summary_field(
            fields::RESOURCE,
            "ConfigMap payments/api-config · OutOfSync",
        ),
        summary_field(
            fields::RESOURCE,
            "Service payments/api · OutOfSync · Missing",
        ),
        summary_field(
            fields::RESOURCE,
            "Job payments/migrate · Degraded : Job has reached the specified backoff limit",
        ),
        summary_field(fields::MORE_RESOURCES, "2"),
    ]
}

/// The summary lines of a synced and healthy Application.
pub fn argo_healthy_fields() -> Vec<kd_api::resources::SummaryField> {
    use kd_api::resources::argo::fields;
    vec![
        summary_field(fields::PROJECT, "checkout"),
        summary_field(fields::DESTINATION, "in-cluster / checkout"),
        summary_field(
            fields::SOURCE,
            "https://git.example.com/apps.git · checkout/api @ main",
        ),
        summary_field(fields::SYNC, "Synced"),
        summary_field(fields::REVISION, "82a578f"),
        summary_field(fields::HEALTH, "Healthy"),
        summary_field(fields::AUTO_SYNC, "automated (prune, selfHeal)"),
    ]
}

/// A cert-manager Certificate of the fixtures (namespace `web`).
pub fn certificate(name: &str) -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(kd_api::resources::cert_manager::certificates()),
        "web",
        name,
    )
}

/// The reason of the failing Challenge of [`failing_issuance`].
pub const CHALLENGE_REASON: &str = "Error accepting authorization: acme: authorization error for \
shop.example.com: 403 urn:ietf:params:acme:error:unauthorized: Invalid response from \
http://shop.example.com/.well-known/acme-challenge/k3Jx9QaZ: 404";

/// The issuance chain of `shop-tls`: its newest CertificateRequest not ready (one
/// older), the ACME Order invalid, its Challenge invalid with its reason.
pub fn failing_issuance(now: UnixMillis) -> kd_api::resources::cert_manager::IssuanceChain {
    use kd_api::resources::cert_manager::{
        self, ChainRead, ChallengeStep, IssuanceChain, OrderStep, RequestStep,
    };
    let step = |id: kd_api::resources::ResourceId, name: &str| {
        ObjectKey::namespaced(Kind::Resource(id), "web", name)
    };
    IssuanceChain {
        requests_read: ChainRead::Listed,
        request: Some(RequestStep {
            key: step(cert_manager::certificate_requests(), "shop-tls-4"),
            severity: Severity::Warning,
            created_at: Some(now - 52 * MINUTE),
            approved: Some("True".to_string()),
            denied: None,
            ready: Some("False".to_string()),
            message: Some("Failed to wait for order resource to become ready".to_string()),
        }),
        older_requests: 1,
        orders_read: ChainRead::Listed,
        order: Some(OrderStep {
            key: step(cert_manager::orders(), "shop-tls-4-2771503842"),
            severity: Severity::Failing,
            created_at: Some(now - 52 * MINUTE),
            state: Some("invalid".to_string()),
            reason: None,
        }),
        challenges_read: ChainRead::Listed,
        challenges: vec![ChallengeStep {
            key: step(cert_manager::challenges(), "shop-tls-4-2771503842-1"),
            severity: Severity::Failing,
            domain: Some("shop.example.com".to_string()),
            state: Some("invalid".to_string()),
            reason: Some(CHALLENGE_REASON.to_string()),
        }],
        more_challenges: 0,
    }
}

/// The summary lines of `shop-tls`: ready, its renewal failing (4 issuances in a row).
pub fn certificate_failing_fields() -> Vec<kd_api::resources::SummaryField> {
    use kd_api::resources::cert_manager::fields;
    vec![
        summary_field(fields::READY, "True"),
        summary_field(
            fields::ISSUING,
            "Failed : The certificate request has failed to complete and will be retried",
        ),
        summary_field(fields::FAILED_ATTEMPTS, "4"),
        summary_field(fields::LAST_FAILURE, "2026-11-14 08:20:00 UTC"),
        summary_field(fields::SECRET, "shop-tls"),
        summary_field(fields::ISSUER, "ClusterIssuer letsencrypt-prod"),
        summary_field(fields::DNS_NAMES, "shop.example.com"),
    ]
}

/// The summary lines of `stats-tls`: ready, renewing, nothing failing.
pub fn certificate_renewing_fields() -> Vec<kd_api::resources::SummaryField> {
    use kd_api::resources::cert_manager::fields;
    vec![
        summary_field(fields::READY, "True"),
        summary_field(
            fields::ISSUING,
            "Renewing : Renewing certificate as renewal was scheduled",
        ),
        summary_field(fields::SECRET, "stats-tls"),
        summary_field(fields::ISSUER, "ClusterIssuer letsencrypt-prod"),
    ]
}

/// The detail of an object of the generic browser, with its summary lines and its
/// issuance chain (a Certificate).
pub fn resource_detail(
    key: ObjectKey,
    fields: Vec<kd_api::resources::SummaryField>,
    issuance: Option<kd_api::resources::cert_manager::IssuanceChain>,
) -> DetailView {
    DetailView {
        key: key.clone(),
        presence: DetailPresence::Present,
        header: DetailHeader {
            kind: key.kind,
            namespace: key.namespace.clone(),
            name: key.name.clone(),
            status: DetailStatus::None,
            freshness: Freshness::Live,
        },
        metadata: MetadataView::default(),
        summary: DetailSummary::Resource(kd_api::resources::ResourceSummary {
            kind_name: String::new(),
            api_version: String::new(),
            severity: Severity::Unknown,
            conditions: Vec::new(),
            fields,
            relations: Vec::new(),
            ports: Vec::new(),
            metadata_only: false,
            issuance: issuance.map(Box::new),
            pods: None,
            release: None,
            application: None,
            rollout: None,
            application_set: None,
        }),
        events: Vec::new(),
        events_read: EventsRead::Done,
        tabs: DetailTab::for_kind(key.kind),
        computed_at: NOW,
    }
}

// ---------------------------------------------------------------- the Issues screen

/// The standard denial of the API server in the message of the store of
/// [`issue_list`] ("Check the permission").
pub const DENIAL_MESSAGE: &str = "AccessDenied: secrets \"db-source\" is forbidden: User \
\"system:serviceaccount:checkout:eso-reader\" cannot get resource \"secrets\" in API group \"\" \
in the namespace \"vault\"";

/// An issue of the list of [`issue_list`].
pub fn issue(
    kind: &str,
    key: ObjectKey,
    reason: kd_api::issues::IssueReason,
    severity: kd_api::issues::IssueSeverity,
    area: kd_api::issues::IssueArea,
    affected: u32,
    since_minutes: i64,
) -> kd_api::issues::Issue {
    use kd_api::issues::{Affected, Issue, IssueFacts, IssueId, IssueObject};
    Issue {
        id: IssueId::new(kind, &key, reason),
        severity,
        reason,
        area,
        cause: IssueObject {
            key,
            kind: kind.to_string(),
            state: None,
            message: None,
            message_at: None,
        },
        facts: IssueFacts::default(),
        since: Some(ESO_NOW - since_minutes * MINUTE),
        since_observed: false,
        affected: Affected {
            count: affected,
            ..Affected::default()
        },
        warnings: 0,
        members: Vec::new(),
        chain: None,
        chain_cause: None,
    }
}

/// A Pod that cannot start, the only one to reach the store its chain ends on: nothing
/// merges, so the problem is the Pod and its chain tags the store.
pub fn lone_issue() -> kd_api::issues::Issue {
    use kd_api::issues::{IssueArea, IssueReason, IssueSeverity};
    let store = issue_list().open.swap_remove(0);
    let mut pod = issue(
        "Pod",
        ObjectKey::namespaced(Kind::Pod, ESO_NAMESPACE, S1_START_POD),
        IssueReason::CannotStart,
        IssueSeverity::Critical,
        IssueArea::Workloads,
        1,
        161,
    );
    pod.cause.state = Some(POD_REASON.to_string());
    pod.chain = store.chain;
    pod.chain_cause = store.chain_cause;
    pod
}

/// [`lone_issue`], when the core is not sure of the store.
pub fn unsure_issue() -> kd_api::issues::Issue {
    let mut issue = lone_issue();
    if let Some(chain) = issue.chain.as_deref_mut() {
        chain.tracks[0].certainty = Certainty::Probable;
        chain.nodes[0].certainty = Certainty::Probable;
    }
    if let Some(cause) = issue.chain_cause.as_mut() {
        cause.certainty = Certainty::Probable;
    }
    issue
}

/// [`lone_issue`] of a Pod whose Secret does not exist ([`absent_secret_chain`]).
pub fn absent_secret_issue() -> kd_api::issues::Issue {
    let chain = absent_secret_chain();
    let mut issue = lone_issue();
    issue.chain_cause = Some(kd_api::issues::ChainCause {
        object: chain.nodes[0].object.clone(),
        certainty: Certainty::Certain,
        rule: chain.tracks[0].rule,
    });
    issue.chain = Some(Box::new(chain));
    issue
}

/// The crash-looping Deployment of [`issue_list`], with the chain of one of its Pods, which
/// ends where it starts.
pub fn workload_issue() -> kd_api::issues::Issue {
    let mut crash = issue_list().open.swap_remove(1);
    let mut chain = s1_pod_chain();
    chain.tracks.truncate(1);
    chain.tracks[0].nodes = vec![3];
    crash.chain_cause = Some(kd_api::issues::ChainCause {
        object: chain.start.clone(),
        certainty: Certainty::Certain,
        rule: chain.tracks[0].rule,
    });
    crash.chain = Some(Box::new(chain));
    crash
}

/// The issue list of the Issues screen (frame A1, on the clock of the ESO view): the
/// store denied with its ExternalSecret, Secret and Pods merged into one issue (the S1
/// chain of a Pod, the standard denial in its message), a crash-looping Deployment, a
/// Certificate that cannot renew, an unschedulable workload and an OutOfSync
/// Application; a watched Certificate and a watched Application; one resolved issue.
pub fn issue_list() -> kd_api::issues::IssueList {
    use kd_api::issues::{
        AffectedPart, ChainCause, IssueArea, IssueCounts, IssueList, IssueReason, IssueSeverity,
        ReplicaCount, ResolvedIssue,
    };
    use kd_api::resources::{ResourceId, argo, cert_manager};
    let resource = |id: ResourceId, namespace: &str, name: &str| {
        ObjectKey::namespaced(Kind::Resource(id), namespace, name)
    };
    let deployments = ResourceId::of("apps", "deployments");
    let mut store = issue(
        "SecretStore",
        ObjectKey::namespaced(Kind::SecretStore, ESO_NAMESPACE, FAILING_STORE),
        IssueReason::SecretStoreDenied,
        IssueSeverity::Critical,
        IssueArea::ExternalSecrets,
        6,
        161,
    );
    store.facts.provider = Some("aws".to_string());
    store.cause.state = Some(STORE_REASON.to_string());
    store.cause.message = Some(DENIAL_MESSAGE.to_string());
    store.cause.message_at = Some(ESO_NOW - 161 * MINUTE);
    store.affected.breakdown = vec![
        AffectedPart {
            kind: "Pod".to_string(),
            reason: Some(IssueReason::CannotStart),
            count: 3,
        },
        AffectedPart {
            kind: "ExternalSecret".to_string(),
            reason: Some(IssueReason::ExternalSecretFailing),
            count: 2,
        },
    ];
    store.members = vec![kd_api::IssueId(
        "Deployment:checkout/api#cannot_start".to_string(),
    )];
    let chain = s1_pod_chain();
    store.chain_cause = Some(ChainCause {
        object: ObjectKey::namespaced(Kind::SecretStore, ESO_NAMESPACE, FAILING_STORE),
        certainty: Certainty::Certain,
        rule: Code::RuleStoreNotReady,
    });
    store.chain = Some(Box::new(chain));
    let mut crash = issue(
        "Deployment",
        resource(deployments, "checkout", "checkout-api"),
        IssueReason::CrashLoopBackOff,
        IssueSeverity::Critical,
        IssueArea::Workloads,
        4,
        168,
    );
    crash.cause.state = Some("CrashLoopBackOff".to_string());
    crash.facts.replicas = Some(ReplicaCount {
        desired: 6,
        available: 2,
    });
    crash.affected.breakdown = vec![AffectedPart {
        kind: "Pod".to_string(),
        reason: Some(IssueReason::CrashLoopBackOff),
        count: 4,
    }];
    let mut renew = issue(
        "Certificate",
        resource(
            cert_manager::certificates(),
            "payments",
            "payments-admin-tls",
        ),
        IssueReason::CertificateRenewalOverdue,
        IssueSeverity::NeedsAttention,
        IssueArea::CertManager,
        2,
        19 * 60,
    );
    renew.cause.state = Some("True".to_string());
    renew.facts.expires_at = Some(ESO_NOW + 3 * 24 * 60 * MINUTE);
    let mut spark = issue(
        "Deployment",
        resource(deployments, "analytics", "spark-worker"),
        IssueReason::Unschedulable,
        IssueSeverity::NeedsAttention,
        IssueArea::Workloads,
        17,
        6,
    );
    spark.cause.state = Some("Unschedulable".to_string());
    spark.cause.message = Some("0/500 nodes are available: 493 Insufficient memory.".to_string());
    spark.affected.breakdown = vec![AffectedPart {
        kind: "Pod".to_string(),
        reason: Some(IssueReason::Unschedulable),
        count: 17,
    }];
    let mut sync = issue(
        "Application",
        resource(argo::applications(), "argocd", "search-indexer"),
        IssueReason::ApplicationOutOfSync,
        IssueSeverity::NeedsAttention,
        IssueArea::ArgoCd,
        1,
        94,
    );
    sync.cause.state = Some("OutOfSync".to_string());
    sync.facts.sync = Some("OutOfSync".to_string());
    sync.facts.health = Some("Healthy".to_string());
    sync.since_observed = true;
    let mut expiring = issue(
        "Certificate",
        resource(cert_manager::certificates(), "analytics", "analytics-tls"),
        IssueReason::CertificateExpiring,
        IssueSeverity::Watching,
        IssueArea::CertManager,
        2,
        9 * 24 * 60,
    );
    expiring.cause.state = Some("True".to_string());
    expiring.facts.expires_at = Some(ESO_NOW + 20 * 24 * 60 * MINUTE);
    let mut progressing = issue(
        "Application",
        resource(argo::applications(), "argocd", "analytics-api"),
        IssueReason::ApplicationProgressing,
        IssueSeverity::Watching,
        IssueArea::ArgoCd,
        1,
        3,
    );
    progressing.cause.state = Some("Progressing".to_string());
    let mut repaired = issue(
        "Deployment",
        resource(deployments, "search", "search-indexer"),
        IssueReason::ImagePull,
        IssueSeverity::Critical,
        IssueArea::Workloads,
        2,
        72 + 20,
    );
    repaired.cause.state = Some("ImagePullBackOff".to_string());
    IssueList {
        at: ESO_NOW,
        pods: Freshness::Live,
        counts: IssueCounts {
            critical: 2,
            needs_attention: 3,
            watching: 2,
            resolved: 1,
        },
        open: vec![store, crash, renew, spark, sync],
        more_open: 0,
        watching: vec![expiring, progressing],
        more_watching: 0,
        resolved: vec![ResolvedIssue {
            issue: repaired,
            cleared_at: ESO_NOW - 20 * MINUTE,
            lasted: Some(72 * MINUTE),
        }],
        resolved_since: ESO_NOW - 9 * 60 * MINUTE,
        unreadable: Vec::new(),
        failed: Vec::new(),
        unanswered: Vec::new(),
    }
}

/// The ESO view fixture with [`issue_list`] received, on the Issues screen (its first
/// issue highlighted, its pane docked).
pub fn issues_view() -> Fixture {
    let mut fixture = eso_view();
    fixture.data.issues = Some(Box::new(issue_list()));
    fixture.data.issues_sent = Some(0);
    fixture
}

/// The Issues screen of [`issues_view`] while `kind-kwok-lab` is open: a context of
/// `~/work/kwok-lab.yaml`, a file opened in the app ([`welcome_files`]), next to the
/// five contexts of frame A7. The picker opened over it (⌘O) shows that file in its
/// files box, its "Forget" disabled.
pub fn issues_from_opened_file() -> Fixture {
    let mut fixture = issues_view();
    let opened = welcome_files();
    let mut contexts = welcome_contexts(fixture.now, None);
    if let Some(lab) = opened
        .contexts
        .iter()
        .find(|context| context.name == WELCOME_OPENED_CONTEXT)
    {
        let mut lab = lab.clone();
        lab.current = true;
        lab.cached_at = Some(fixture.now - MINUTE);
        contexts.insert(0, lab);
    }
    fixture.contexts = contexts;
    fixture.kubeconfig = opened.kubeconfig.clone();
    fixture
}

/// Serves the ExternalSecrets of ESO (`external-secrets.io/v1`) in `fixture`, listable
/// and watchable (their sidebar entry, which opens the External Secrets view, shows),
/// keeping the kinds already there.
pub fn serve_external_secrets(fixture: &mut Fixture) {
    use kd_api::resources::{KindCategory, ResourceId, ResourceKind};
    let id = ResourceId::of("external-secrets.io", "externalsecrets");
    let mut kinds = (*fixture.kinds).clone();
    if kinds.get(id).is_none() {
        kinds.kinds.push(ResourceKind {
            id,
            kind: Kind::ExternalSecret,
            name: "ExternalSecret".to_string(),
            group: "external-secrets.io".to_string(),
            version: "v1".to_string(),
            plural: "externalsecrets".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Custom,
            dedicated_page: false,
        });
    }
    fixture.kinds = std::sync::Arc::new(kinds);
}

/// Serves the Argo CD Applications (`argoproj.io/v1alpha1`) and the cert-manager
/// Certificates (`cert-manager.io/v1`) in `fixture`, listable and watchable (their
/// sidebar entries show), keeping the kinds already there.
pub fn serve_add_ons(fixture: &mut Fixture) {
    use kd_api::resources::{KindCategory, ResourceId, ResourceKind, argo, cert_manager};
    let kind =
        |id: ResourceId, name: &str, group: &str, version: &str, plural: &str| ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: version.to_string(),
            plural: plural.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Custom,
            dedicated_page: false,
        };
    let mut kinds = (*fixture.kinds).clone();
    for added in [
        kind(
            argo::applications(),
            "Application",
            argo::GROUP,
            "v1alpha1",
            argo::APPLICATIONS,
        ),
        kind(
            cert_manager::certificates(),
            "Certificate",
            cert_manager::GROUP,
            "v1",
            cert_manager::CERTIFICATES,
        ),
    ] {
        if kinds.get(added.id).is_none() {
            kinds.kinds.push(added);
        }
    }
    fixture.kinds = std::sync::Arc::new(kinds);
}

/// The periodic readings of the add-ons of [`serve_add_ons`] in `summary`, taken at
/// `at`, as [`issue_list`] counts them: 14 Applications, `search-indexer` OutOfSync and
/// `analytics-api` Progressing; 9 Certificates, all Ready, `payments-admin-tls` and
/// `analytics-tls` ending within 30 days.
pub fn add_on_readings(summary: &mut kd_api::overview::OverviewSummary, at: UnixMillis) {
    use kd_api::overview::{
        ApplicationCounts, ApplicationState, CertificateCounts, CertificateState, Reading,
    };
    use kd_api::resources::{argo, cert_manager};
    let application = |name: &str, sync: &str, health: &str| ApplicationState {
        key: ObjectKey::namespaced(Kind::Resource(argo::applications()), "argocd", name),
        sync: Some(sync.to_string()),
        health: Some(health.to_string()),
    };
    let certificate = |namespace: &str, name: &str, days: i64| CertificateState {
        key: ObjectKey::namespaced(
            Kind::Resource(cert_manager::certificates()),
            namespace,
            name,
        ),
        ready: Some("True".to_string()),
        secret: Some(name.to_string()),
        message: None,
        not_before: None,
        not_after: Some(at + days * DAY),
        renewal_at: None,
        never_issued: false,
    };
    summary.kinds.applications = Reading::Ready {
        value: ApplicationCounts {
            total: 14,
            degraded: 0,
            missing: 0,
            out_of_sync: 1,
            progressing: 1,
            suspended: 0,
            deleting: Vec::new(),
            attention: vec![
                application("search-indexer", "OutOfSync", "Healthy"),
                application("analytics-api", "Synced", "Progressing"),
            ],
        },
        at,
        truncated: false,
    };
    summary.kinds.certificates = Reading::Ready {
        value: CertificateCounts {
            total: 9,
            not_ready: 0,
            expiring: 2,
            deleting: Vec::new(),
            attention: vec![
                certificate("payments", "payments-admin-tls", 3),
                certificate("analytics", "analytics-tls", 20),
            ],
        },
        at,
        truncated: false,
    };
}

/// The UI state of the Issues screen on [`issue_list`]: the first issue highlighted.
pub fn issues_ui() -> UiState {
    let mut ui = UiState {
        screen: Screen::Issues,
        sidebar_cursor: Screen::Issues.into(),
        focus: Region::Table,
        ..UiState::default()
    };
    crate::issues::reconcile(&mut ui, Some(&issue_list()));
    ui
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_has_twelve_contexts_and_one_current() {
        let contexts = fixture_contexts(1_000_000_000_000);
        assert_eq!(contexts.len(), 12);
        assert_eq!(contexts.iter().filter(|context| context.current).count(), 1);
        assert_eq!(contexts[0].name, FIXTURE_CONTEXT);
        assert!(contexts.iter().any(|context| context.cached_at.is_none()));
        assert_eq!(contexts[1].auth.plugin(), Some("aws"));
        let short = |name: &str| {
            contexts
                .iter()
                .find(|context| context.name == name)
                .map(|context| context.short_name.clone())
        };
        assert_eq!(
            short("arn:aws:eks:eu-west-1:123456789012:cluster/payments").as_deref(),
            Some("payments")
        );
        assert_eq!(
            short("gke_acme-data_europe-west1_analytics").as_deref(),
            Some("analytics")
        );
        assert_eq!(short("minikube").as_deref(), Some("minikube"));
    }
}
