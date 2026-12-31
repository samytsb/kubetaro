//! The cluster overview: the dashboard summary ("now") and its local history over
//! 1 h, 24 h and 7 days (user decision "compteurs dans le cache local").
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::SubscribeOverview`] with an [`OverviewRange`] starts (or changes)
//!   the subscription. The host answers at its next tick with
//!   [`crate::Event::OverviewUpdated`] (the [`OverviewSummary`]) and
//!   [`crate::Event::OverviewSeriesUpdated`] (the [`OverviewSeries`] of the range).
//!   Then the summary is sent again when it changed, at most every
//!   [`OVERVIEW_SUMMARY_INTERVAL_MS`], and the series once per closed minute (and at
//!   once when the range changes).
//! - [`crate::Command::UnsubscribeOverview`] stops the events. Sampling goes on: the
//!   history is kept whether the dashboard is open or not.
//! - Both events travel in the usual [`crate::Envelope`]: drop one whose `context_gen`
//!   is not the current one. The live host keeps the subscription across an engine
//!   rebuild (another partition), so the UI never needs to subscribe again.
//!
//! # Where the numbers come from
//!
//! Nothing here needs a metrics server: no CPU, no memory.
//!
//! - Pods, ExternalSecrets and Warning Events come from the watches of the engine
//!   (their [`Freshness`] says whether they are live or cached).
//! - Secrets come from the engine too ([`SecretsOverview`]): the Secrets it holds
//!   through its metadata watches, in the namespaces it follows only (those that hold
//!   ExternalSecrets or the selected Pod). They are never counted cluster-wide, so
//!   the UI labels that count as scoped.
//! - Nodes, Deployments, Services, Ingresses, Endpoints, ConfigMaps,
//!   PersistentVolumeClaims and the access kinds come from light periodic LISTs of the
//!   live host ([`KindReadings`], one [`Reading`] per kind): counts (`limit=1` and
//!   `remainingItemCount`) or `Table` pages, at most a few requests per minute, never a
//!   GET per object. The last readings are kept in the local store, so an offline start
//!   shows them with their age.
//! - Argo CD Applications and cert-manager Certificates are two more `Table` readings,
//!   asked only when the cluster serves their CRD ([`KindReadings::applications`],
//!   [`KindReadings::certificates`], else [`Reading::Pending`]). With the bounded lists
//!   of the other `Table` readings (pending claims, `NotReady` nodes, unavailable
//!   Deployments), they feed the issue list ([`crate::issues`]).
//! - The history is one sample per minute, kept in the local store of the context:
//!   minutes for 24 hours, hours for 7 days. Restarts are the increase of the
//!   containers' `restartCount` between samples; successful syncs are new
//!   `status.refreshTime` values; failed syncs and warnings are occurrences of Warning
//!   Events (the increase of their `count`). Time when the app was closed has no
//!   sample ([`OverviewBucket::covered`] is 0).
//!
//! Every string is a Kubernetes name, reason or kind (never translated) or a raw
//! cluster message already sanitized by the core ([`crate::text::display_safe`]). No
//! payload holds a Secret value or per-Pod data.

use serde::{Deserialize, Serialize};

use crate::charts::EsoSegments;
use crate::codes::Code;
use crate::freshness::Freshness;
use crate::key::ObjectKey;
use crate::time::{DurationMillis, UnixMillis};

/// Shortest time between two [`crate::Event::OverviewUpdated`] (the summary is sent
/// only when it changed).
pub const OVERVIEW_SUMMARY_INTERVAL_MS: DurationMillis = 5_000;

/// Most Warning Events of one namespace in [`WarningsOverview::latest`]: as many as the page
/// shows, whatever the namespaces picked.
pub const OVERVIEW_MAX_WARNINGS: usize = 6;

/// Most ExternalSecrets in [`ExternalSecretsOverview::failing`].
pub const OVERVIEW_MAX_FAILING: usize = 10;

/// Most claims in [`PvcCounts::pending_claims`].
pub const OVERVIEW_MAX_PENDING_CLAIMS: usize = 10;

/// Most namespaces in [`DeploymentCounts::top_namespaces`].
pub const OVERVIEW_TOP_NAMESPACES: usize = 5;

/// Most nodes in [`NodeCounts::not_ready_nodes`].
pub const OVERVIEW_MAX_NOT_READY_NODES: usize = 50;

/// Most Deployments in [`DeploymentCounts::unavailable`].
pub const OVERVIEW_MAX_UNAVAILABLE_DEPLOYMENTS: usize = 50;

/// Most Applications in [`ApplicationCounts::attention`].
pub const OVERVIEW_MAX_APPLICATIONS: usize = 50;

/// Most Certificates in [`CertificateCounts::attention`].
pub const OVERVIEW_MAX_CERTIFICATES: usize = 50;

/// Most objects of one reading in the lists of those that are being deleted.
pub const OVERVIEW_MAX_DELETING: usize = 50;

/// Longest message of a [`OverviewWarning`], in characters (a longer one is cut).
pub const OVERVIEW_MESSAGE_MAX_CHARS: usize = 300;

const MINUTE_MS: DurationMillis = 60_000;
const HOUR_MS: DurationMillis = 60 * MINUTE_MS;

// ------------------------------------------------------------------ range

/// The history shown by the charts.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum OverviewRange {
    /// The last hour: 60 buckets of 1 minute.
    Hour,
    /// The last 24 hours: 24 buckets of 1 hour.
    #[default]
    Day,
    /// The last 7 days: 28 buckets of 6 hours.
    Week,
}

impl OverviewRange {
    /// The ranges in the order of the range switch ("1 h", "24 h", "7 j").
    pub const ALL: [OverviewRange; 3] =
        [OverviewRange::Hour, OverviewRange::Day, OverviewRange::Week];

    /// The stable string form (its serde form).
    pub fn as_str(self) -> &'static str {
        match self {
            OverviewRange::Hour => "hour",
            OverviewRange::Day => "day",
            OverviewRange::Week => "week",
        }
    }

    /// Length of one bucket: 1 minute, 1 hour or 6 hours.
    pub fn bucket_ms(self) -> DurationMillis {
        match self {
            OverviewRange::Hour => MINUTE_MS,
            OverviewRange::Day => HOUR_MS,
            OverviewRange::Week => 6 * HOUR_MS,
        }
    }

    /// Number of buckets: 60, 24 or 28.
    pub fn bucket_count(self) -> usize {
        match self {
            OverviewRange::Hour => 60,
            OverviewRange::Day => 24,
            OverviewRange::Week => 28,
        }
    }

    /// Time covered by the buckets.
    pub fn span_ms(self) -> DurationMillis {
        self.bucket_ms() * self.bucket_count() as DurationMillis
    }

    /// Start of the bucket that contains `time`. Buckets are aligned on UTC (6-hour
    /// buckets start at 00:00, 06:00, 12:00 and 18:00 UTC).
    pub fn bucket_start(self, time: UnixMillis) -> UnixMillis {
        time - time.rem_euclid(self.bucket_ms())
    }

    /// The starts of the buckets of a series at `now`, oldest first: the last bucket
    /// contains `now` (it is partial).
    pub fn bucket_starts(self, now: UnixMillis) -> Vec<UnixMillis> {
        let last = self.bucket_start(now);
        let count = self.bucket_count() as i64;
        (0..count)
            .map(|index| last - (count - 1 - index) * self.bucket_ms())
            .collect()
    }
}

// ------------------------------------------------------------------ readings

/// The state of one periodic reading of the live host.
///
/// The JSON form is internally tagged: `{"state": "ready", "value": 42, "at": ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Reading<T> {
    /// Not read yet (first read pending, or never connected).
    #[default]
    Pending,
    /// The last successful read. A later failure keeps it (with its `at`): the UI shows
    /// its age.
    Ready {
        /// What was read.
        value: T,
        /// When.
        at: UnixMillis,
        /// The list was cut at the probe row limit: counts are lower bounds.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
    },
    /// The LIST was refused (403): the user may not list this kind cluster-wide.
    Forbidden {
        /// When the refusal was observed.
        at: UnixMillis,
    },
    /// The LIST failed and nothing was read before (`watch.unreachable`,
    /// `watch.error`, ... ; a kind the server does not serve gives `detail.not_found`).
    Failed {
        /// What failed.
        code: Code,
        /// When.
        at: UnixMillis,
    },
}

impl<T> Reading<T> {
    /// The value read, if any.
    pub fn value(&self) -> Option<&T> {
        match self {
            Reading::Ready { value, .. } => Some(value),
            _ => None,
        }
    }

    /// When the reading was taken (or refused, or failed).
    pub fn at(&self) -> Option<UnixMillis> {
        match self {
            Reading::Pending => None,
            Reading::Ready { at, .. } | Reading::Forbidden { at } | Reading::Failed { at, .. } => {
                Some(*at)
            }
        }
    }
}

/// Nodes by state (the `Status` column of `kubectl get nodes`). A cordoned node counts
/// as `scheduling_disabled` whether it is ready or not.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NodeCounts {
    /// `Ready`.
    pub ready: u32,
    /// `NotReady` or `Unknown`.
    pub not_ready: u32,
    /// `…,SchedulingDisabled` (cordoned).
    pub scheduling_disabled: u32,
    /// The names of the `NotReady` (or `Unknown`) nodes, cordoned or not, from the
    /// `Name` cell of the same pages, sorted, at most [`OVERVIEW_MAX_NOT_READY_NODES`].
    /// Empty from an older host.
    #[serde(default)]
    pub not_ready_nodes: Vec<String>,
}

impl NodeCounts {
    /// Every node.
    pub fn total(&self) -> u32 {
        self.ready + self.not_ready + self.scheduling_disabled
    }
}

/// A count of one namespace (unavailable replicas, failing Pods).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamespaceCount {
    /// The namespace.
    pub namespace: String,
    /// The count.
    pub count: u32,
}

/// Deployments and their unavailable replicas (desired minus available, from the
/// `Ready` and `Available` columns).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeploymentCounts {
    /// Every Deployment.
    pub total: u32,
    /// Deployments with at least one unavailable replica ("31 dégradés").
    pub degraded: u32,
    /// Those of them with no replica available.
    #[serde(default)]
    pub none_available: u32,
    /// Unavailable replicas of every Deployment.
    pub unavailable_replicas: u32,
    /// The namespaces with the most unavailable replicas, most first, at most
    /// [`OVERVIEW_TOP_NAMESPACES`] (ties by name).
    pub top_namespaces: Vec<NamespaceCount>,
    /// The Deployments with unavailable replicas, from the rows of the same pages: those
    /// without any available replica first, then the most unavailable, then by key; at
    /// most [`OVERVIEW_MAX_UNAVAILABLE_DEPLOYMENTS`]. Empty from an older host.
    #[serde(default)]
    pub unavailable: Vec<UnavailableDeployment>,
}

/// One object that is being deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletingObject {
    /// The object.
    pub key: ObjectKey,
    /// `metadata.deletionTimestamp`.
    pub at: UnixMillis,
}

/// One Deployment with unavailable replicas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnavailableDeployment {
    /// The Deployment (kind [`crate::Kind::Resource`] of `deployments.apps`, so that the
    /// generic browser opens it).
    pub key: ObjectKey,
    /// Desired replicas (the right part of `Ready`).
    pub desired: u32,
    /// Available replicas (`Available`).
    pub available: u32,
}

/// One Argo CD Application that is not synced and healthy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationState {
    /// The Application (kind [`crate::Kind::Resource`] of `applications.argoproj.io`).
    pub key: ObjectKey,
    /// The `Sync Status` cell (`OutOfSync`, `Unknown`).
    pub sync: Option<String>,
    /// The `Health Status` cell (`Degraded`, `Missing`, `Progressing`, `Suspended`).
    pub health: Option<String>,
}

/// Argo CD Applications by state (the printer columns of the CRD).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApplicationCounts {
    /// Every Application.
    pub total: u32,
    /// Health `Degraded`.
    pub degraded: u32,
    /// Health `Missing`.
    pub missing: u32,
    /// Sync `OutOfSync`.
    pub out_of_sync: u32,
    /// Health `Progressing`.
    pub progressing: u32,
    /// Health `Suspended`.
    pub suspended: u32,
    /// The Applications that are not synced and healthy: degraded or missing first, then
    /// out of sync, then progressing or suspended, then by key; at most
    /// [`OVERVIEW_MAX_APPLICATIONS`].
    pub attention: Vec<ApplicationState>,
    /// Those that are being deleted, the oldest first, at most [`OVERVIEW_MAX_DELETING`].
    #[serde(default)]
    pub deleting: Vec<DeletingObject>,
}

/// One cert-manager Certificate that is not ready or ends within 30 days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateState {
    /// The Certificate (kind [`crate::Kind::Resource`] of `certificates.cert-manager.io`).
    pub key: ObjectKey,
    /// The `Ready` cell (`True`, `False`, `Unknown`).
    pub ready: Option<String>,
    /// The `Secret` cell (`spec.secretName`).
    pub secret: Option<String>,
    /// The `Status` cell (the message of the `Ready` condition), sanitized.
    pub message: Option<String>,
    /// `status.notBefore`: since when the certificate in use is valid.
    #[serde(default)]
    pub not_before: Option<UnixMillis>,
    /// `status.notAfter`.
    pub not_after: Option<UnixMillis>,
    /// `status.renewalTime`.
    pub renewal_at: Option<UnixMillis>,
    /// It never had a certificate: neither `status.notAfter` nor `status.revision`.
    #[serde(default)]
    pub never_issued: bool,
}

/// Whether a Certificate is critical: nothing says that it is ready, or it expired. `ready` is
/// the status of its `Ready` condition, `left` how long it is still valid.
pub fn certificate_fails(ready: Option<&str>, left: Option<UnixMillis>) -> bool {
    ready != Some("True") || left.is_some_and(|left| left <= 0)
}

/// cert-manager Certificates by state.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CertificateCounts {
    /// Every Certificate.
    pub total: u32,
    /// `Ready` not `True`.
    pub not_ready: u32,
    /// Ending within 30 days at the time of the reading (expired ones included).
    pub expiring: u32,
    /// The Certificates not ready or ending within 30 days: not ready or expired first,
    /// then the soonest end, then by key; at most [`OVERVIEW_MAX_CERTIFICATES`].
    pub attention: Vec<CertificateState>,
    /// Those that are being deleted, the oldest first, at most [`OVERVIEW_MAX_DELETING`].
    #[serde(default)]
    pub deleting: Vec<DeletingObject>,
}

/// Services by `spec.type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ServiceCounts {
    /// `ClusterIP` (headless included).
    pub cluster_ip: u32,
    /// `NodePort`.
    pub node_port: u32,
    /// `LoadBalancer`.
    pub load_balancer: u32,
    /// `ExternalName`.
    pub external_name: u32,
    /// Any other value.
    pub other: u32,
}

impl ServiceCounts {
    /// Every Service.
    pub fn total(&self) -> u32 {
        self.cluster_ip + self.node_port + self.load_balancer + self.external_name + self.other
    }
}

/// Endpoints objects with at least one ready address ("Endpoints prêts 97 %").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EndpointCounts {
    /// With at least one ready address.
    pub ready: u32,
    /// Every Endpoints object (one per Service with a selector).
    pub total: u32,
}

/// PersistentVolumeClaims by phase.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PvcCounts {
    /// `Bound`.
    pub bound: u32,
    /// `Pending`.
    pub pending: u32,
    /// `Lost` or any other phase.
    pub other: u32,
    /// The pending claims (kind [`crate::Kind::Resource`] of
    /// `persistentvolumeclaims`, so that the generic browser opens them), at most
    /// [`OVERVIEW_MAX_PENDING_CLAIMS`], by namespace and name.
    pub pending_claims: Vec<ObjectKey>,
    /// Those that are being deleted, the oldest first, at most [`OVERVIEW_MAX_DELETING`].
    #[serde(default)]
    pub deleting: Vec<DeletingObject>,
}

impl PvcCounts {
    /// Every claim.
    pub fn total(&self) -> u32 {
        self.bound + self.pending + self.other
    }
}

/// The periodic readings of the live host, one per kind.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KindReadings {
    /// Nodes by state.
    pub nodes: Reading<NodeCounts>,
    /// Deployments.
    pub deployments: Reading<DeploymentCounts>,
    /// Services by type.
    pub services: Reading<ServiceCounts>,
    /// Ingresses.
    pub ingresses: Reading<u32>,
    /// Endpoints with a ready address.
    pub endpoints: Reading<EndpointCounts>,
    /// ConfigMaps.
    pub config_maps: Reading<u32>,
    /// PersistentVolumeClaims.
    pub persistent_volume_claims: Reading<PvcCounts>,
    /// Roles.
    pub roles: Reading<u32>,
    /// ClusterRoles.
    pub cluster_roles: Reading<u32>,
    /// RoleBindings.
    pub role_bindings: Reading<u32>,
    /// ClusterRoleBindings.
    pub cluster_role_bindings: Reading<u32>,
    /// ServiceAccounts.
    pub service_accounts: Reading<u32>,
    /// Argo CD Applications, when the cluster serves their CRD (else
    /// [`Reading::Pending`]).
    pub applications: Reading<ApplicationCounts>,
    /// cert-manager Certificates, when the cluster serves their CRD (else
    /// [`Reading::Pending`]).
    pub certificates: Reading<CertificateCounts>,
}

// ------------------------------------------------------------------ summary

/// Pods by status, as the Status column of `kubectl get pods` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PodCounts {
    /// Phase `Running`, not failing (ready or not, terminating included).
    pub running: u32,
    /// Starting or waiting, not failing (`Pending`, `SchedulingGated`, `ContainerCreating`,
    /// `Init:0/1`): the rows of the view "En attente" of the Pods.
    pub pending: u32,
    /// `CrashLoopBackOff` (of a container or an init container).
    pub crash_loop_back_off: u32,
    /// `ImagePullBackOff` or `ErrImagePull`.
    pub image_pull_back_off: u32,
    /// Every other failure (`Error`, `OOMKilled`, `CreateContainerConfigError`,
    /// `Evicted`, phase `Failed`).
    pub failed: u32,
    /// Phase `Succeeded` (`Completed`).
    pub succeeded: u32,
    /// Anything else (`Unknown`, no phase yet, `Terminating` before it ran).
    pub other: u32,
}

impl PodCounts {
    /// Every Pod.
    pub fn total(&self) -> u32 {
        self.running
            + self.pending
            + self.crash_loop_back_off
            + self.image_pull_back_off
            + self.failed
            + self.succeeded
            + self.other
    }

    /// The failing Pods ("Pods en échec"): `CrashLoopBackOff`, image pull failures and
    /// every other failure.
    pub fn failing(&self) -> u32 {
        self.crash_loop_back_off + self.image_pull_back_off + self.failed
    }
}

/// The Pods part of the summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodsOverview {
    /// Freshness of the Pod watch (live, or cache at startup).
    pub freshness: Freshness,
    /// Pods by status now.
    pub counts: PodCounts,
    /// Container restarts during the last 60 minutes ("Redémarrages par heure").
    pub restarts_last_hour: u32,
    /// How much of the last 60 minutes was sampled, in whole minutes, the current one
    /// included (less than an hour after a start: "depuis 12 min").
    pub restarts_covered: DurationMillis,
    /// Failing Pods 24 hours ago ("56 il y a 24 h"), from the history.
    pub failing_day_ago: Option<u32>,
    /// Restarts during the hour that ended 24 hours ago ("310 il y a 24 h").
    pub restarts_day_ago: Option<u32>,
    /// The namespaces with the most failing Pods ([`PodCounts::failing`]), most first,
    /// at most [`OVERVIEW_TOP_NAMESPACES`] (ties by name). Empty from an older host.
    #[serde(default)]
    pub failing_namespaces: Vec<NamespaceCount>,
}

/// One failing ExternalSecret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailingExternalSecret {
    /// Which one.
    pub key: ObjectKey,
    /// `lastTransitionTime` of its `Ready=False` condition ("depuis 18:31").
    pub since: Option<UnixMillis>,
}

/// The ExternalSecrets part of the summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSecretsOverview {
    /// Freshness of the ExternalSecret watch ([`Freshness::Untracked`] when ESO is
    /// absent or not watched).
    pub freshness: Freshness,
    /// Every ExternalSecret.
    pub total: u32,
    /// Failing, late, synced, unknown (the segments of the ESO view).
    pub segments: EsoSegments,
    /// The failing ones, oldest failure first, at most [`OVERVIEW_MAX_FAILING`].
    pub failing: Vec<FailingExternalSecret>,
}

/// One Warning Event of the "Événements récents" list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewWarning {
    /// Last occurrence (`lastTimestamp`, else `eventTime`, else creation).
    pub at: UnixMillis,
    /// `reason` (`BackOff`, `FailedScheduling`), never translated.
    pub reason: String,
    /// Kind of the involved object (`Pod`, `ExternalSecret`), never translated.
    pub kind: String,
    /// Namespace of the involved object.
    pub namespace: Option<String>,
    /// Name of the involved object.
    pub name: String,
    /// Occurrences (`count`, or `series.count`).
    pub count: u32,
    /// The raw message, sanitized and cut at [`OVERVIEW_MESSAGE_MAX_CHARS`].
    pub message: String,
}

/// The Warning Events part of the summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarningsOverview {
    /// Freshness of the Warning Event watch: [`Freshness::Untracked`] until it was read.
    pub freshness: Freshness,
    /// The first reading failed for another reason than a 403: `latest` holds at most what the
    /// cache kept.
    #[serde(default)]
    pub failed: bool,
    /// The latest Warning Events, newest first, at most [`OVERVIEW_MAX_WARNINGS`] about the
    /// objects of one namespace, and as many about those that have none.
    pub latest: Vec<OverviewWarning>,
}

/// The Secrets the engine holds through its metadata watches: those of the namespaces
/// it follows (the namespaces that hold ExternalSecrets, and the one of the selected
/// Pod), never a cluster-wide count. Names only: no value, no key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretsOverview {
    /// Freshness of the Secret watches of the namespaces counted, as a whole;
    /// [`Freshness::Untracked`] when no namespace is followed, [`Freshness::Forbidden`]
    /// when every followed namespace refused its Secrets (403).
    pub freshness: Freshness,
    /// Secrets in the followed namespaces whose Secrets can be read.
    pub total: u32,
    /// Of them, the Secrets an ExternalSecret of the same namespace writes (its
    /// `spec.target.name`, `creationPolicy` other than `None`).
    pub managed: u32,
    /// Followed namespaces that refused their Secrets (403): left out of `total` and
    /// `managed`, so a count with some is only a lower bound.
    pub refused_namespaces: u32,
}

impl Default for SecretsOverview {
    fn default() -> Self {
        SecretsOverview {
            freshness: Freshness::Untracked,
            total: 0,
            managed: 0,
            refused_namespaces: 0,
        }
    }
}

impl SecretsOverview {
    /// Whether at least one namespace is followed (else the count is "non suivi").
    pub fn tracked(&self) -> bool {
        self.freshness != Freshness::Untracked
    }

    /// Whether every followed namespace refused its Secrets: there is no count at all.
    pub fn forbidden(&self) -> bool {
        matches!(self.freshness, Freshness::Forbidden { .. })
    }

    /// Whether the count leaves out namespaces that refused their Secrets.
    pub fn partial(&self) -> bool {
        self.refused_namespaces > 0 && !self.forbidden()
    }
}

/// The dashboard summary: what the cluster looks like now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewSummary {
    /// When it was computed (host clock).
    pub at: UnixMillis,
    /// Pods.
    pub pods: PodsOverview,
    /// Periodic readings of the other kinds.
    pub kinds: KindReadings,
    /// Secrets, in the namespaces the engine follows.
    #[serde(default)]
    pub secrets: SecretsOverview,
    /// ExternalSecrets.
    pub external_secrets: ExternalSecretsOverview,
    /// Warning Events.
    pub warnings: WarningsOverview,
    /// Start of the oldest sample of the history ("Collecte depuis …"), `None` before
    /// the first minute closes.
    pub collecting_since: Option<UnixMillis>,
}

// ------------------------------------------------------------------ series

/// One bucket of the history. Counters are sums over the sampled minutes of the
/// bucket; gauges (`Option`) are the last sample of the bucket that has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OverviewBucket {
    /// Start of the bucket.
    pub start: UnixMillis,
    /// Time of the bucket covered by samples (whole minutes); 0: no data (the app was
    /// closed), to hatch.
    pub covered: DurationMillis,
    /// Pods by status at the end of the bucket; `None` while the Pod list was not live.
    pub pods: Option<PodCounts>,
    /// Container restarts during the bucket.
    pub restarts: u32,
    /// Warning Event occurrences during the bucket.
    pub warnings: u32,
    /// Successful ExternalSecret syncs (new `refreshTime` values).
    pub syncs_succeeded: u32,
    /// Failed ExternalSecret syncs (Warning Event occurrences on ExternalSecrets).
    pub syncs_failed: u32,
    /// ExternalSecrets failing at the end of the bucket.
    pub external_secrets_failing: Option<u32>,
    /// Time of the bucket during which at least one ExternalSecret was failing (the
    /// failure window, minute precision).
    pub external_secrets_failing_ms: DurationMillis,
    /// Ready nodes at the end of the bucket.
    pub nodes_ready: Option<u32>,
    /// Every node at the end of the bucket.
    pub nodes_total: Option<u32>,
    /// Pending PersistentVolumeClaims at the end of the bucket.
    pub pvc_pending: Option<u32>,
}

/// The history of one range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewSeries {
    /// The range.
    pub range: OverviewRange,
    /// Length of one bucket ([`OverviewRange::bucket_ms`]).
    pub bucket_ms: DurationMillis,
    /// When it was computed; the last bucket contains it.
    pub at: UnixMillis,
    /// [`OverviewRange::bucket_count`] buckets, oldest first.
    pub buckets: Vec<OverviewBucket>,
    /// Start of the oldest sample of the history, `None` before the first one.
    pub collecting_since: Option<UnixMillis>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_have_their_buckets() {
        assert_eq!(OverviewRange::Hour.span_ms(), HOUR_MS);
        assert_eq!(OverviewRange::Day.span_ms(), 24 * HOUR_MS);
        assert_eq!(OverviewRange::Week.span_ms(), 7 * 24 * HOUR_MS);
        let now = 100 * 24 * HOUR_MS + 7 * HOUR_MS + 30 * MINUTE_MS;
        for range in OverviewRange::ALL {
            let starts = range.bucket_starts(now);
            assert_eq!(starts.len(), range.bucket_count());
            let last = *starts.last().unwrap();
            assert!(last <= now && now < last + range.bucket_ms());
            assert!(
                starts
                    .windows(2)
                    .all(|pair| pair[1] - pair[0] == range.bucket_ms())
            );
        }
        assert_eq!(
            OverviewRange::Week.bucket_start(now),
            100 * 24 * HOUR_MS + 6 * HOUR_MS
        );
    }

    #[test]
    fn readings_are_tagged() {
        let ready: Reading<u32> = Reading::Ready {
            value: 3,
            at: 10,
            truncated: false,
        };
        assert_eq!(
            serde_json::to_string(&ready).unwrap(),
            r#"{"state":"ready","value":3,"at":10}"#
        );
        let back: Reading<u32> = serde_json::from_str(r#"{"state":"pending"}"#).unwrap();
        assert_eq!(back, Reading::Pending);
        let failed: Reading<NodeCounts> = Reading::Failed {
            code: Code::WatchUnreachable,
            at: 5,
        };
        let json = serde_json::to_string(&failed).unwrap();
        assert_eq!(
            serde_json::from_str::<Reading<NodeCounts>>(&json).unwrap(),
            failed
        );
        assert_eq!(KindReadings::default().nodes.at(), None);
    }

    #[test]
    fn counts_add_up() {
        let pods = PodCounts {
            running: 49_268,
            pending: 410,
            crash_loop_back_off: 214,
            image_pull_back_off: 66,
            failed: 32,
            succeeded: 10,
            other: 0,
        };
        assert_eq!(pods.total(), 50_000);
        assert_eq!(pods.failing(), 312);
        let nodes = NodeCounts {
            ready: 493,
            not_ready: 5,
            scheduling_disabled: 2,
            not_ready_nodes: Vec::new(),
        };
        assert_eq!(nodes.total(), 500);
    }
}
