//! The Issues screen: what is failing in the cluster, one row per problem, grouped by
//! root cause.
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::SubscribeIssues`] starts the subscription. The host answers at
//!   its next tick with [`crate::Event::IssuesUpdated`] (an [`IssueList`]), then sends it
//!   again when it changed, at most every [`ISSUES_INTERVAL_MS`].
//! - [`crate::Command::UnsubscribeIssues`] stops the events (never stale). The host goes
//!   on computing the list, so that "Resolved today" holds what cleared while the screen
//!   was closed.
//! - The event travels in the usual [`crate::Envelope`]: drop one whose `context_gen` is
//!   not the current one. The live host keeps the subscription (and the resolved issues)
//!   across an engine rebuild, so the UI never needs to subscribe again.
//! - Nothing else is needed to draw the screen and its pane: an issue carries its cause,
//!   its numbers, its affected objects and, for a cause the "Why?" chain covers (a Pod or
//!   an ExternalSecret), the chain the core computed from its cached state. Moving over
//!   the list sends nothing.
//!
//! # Where the issues come from
//!
//! The host computes the list from what it already holds (phase 1; only the volumes nearly full
//! have a request of their own), then merges the issues that share a root cause (phase 2):
//!
//! - **Pods** (watch): failing Pods grouped by their controller owner (a ReplicaSet
//!   named `<deployment>-<pod-template-hash>` whose Pods carry that hash label is
//!   folded into its Deployment; a Pod without owner is its own group) and by reason:
//!   `CrashLoopBackOff`, image pull failures, `CreateContainerConfigError` and the other
//!   start errors, `OOMKilled` and `Error`, `Evicted`, and `Pending` with
//!   `PodScheduled=False` (`Unschedulable`).
//! - **ExternalSecrets** failing or late, **SecretStores** and **ClusterSecretStores**
//!   not ready (watches).
//! - **Deployments** with unavailable replicas, **Nodes** `NotReady`, pending
//!   **PersistentVolumeClaims**, Argo CD **Applications** and cert-manager
//!   **Certificates**: the periodic readings of the live host
//!   ([`crate::overview::KindReadings`]).
//! - **Volumes nearly full** ([`IssueReason::VolumeNearlyFull`]): the one source the host asks
//!   for, a light request every 10 minutes to the Prometheus the user picked
//!   ([`crate::Command::WatchVolumes`]); nothing is asked without one.
//! - **Warning Events** (watch) give the earliest `since` and the [`Issue::warnings`] of
//!   the issues whose objects they name; they never make an issue on their own.
//!
//! Phase 2 computes the "Why?" chain of one representative per issue (a failing Pod of
//! the group, or the ExternalSecret) from the cached state only: no chain request, no
//! new namespace of interest, nothing sent to the cluster; at most
//! [`ISSUES_MAX_CHAINS`] chains per recompute, the others reused from the previous
//! ones. Issues whose main track ends on the same *certain* cause object become one
//! issue rooted at that object ([`Issue::members`]); a *probable* cause never merges
//! ([`Issue::chain_cause`]).
//!
//! # Severity
//!
//! - [`IssueSeverity::Critical`]: failing Pods (any reason but `Unschedulable`), an
//!   ExternalSecret that fails, a store not ready, a Deployment without an available
//!   replica, a Node `NotReady`, an Application `Degraded` or `Missing`, a Certificate
//!   not ready or expired, a volume 97 % full.
//! - [`IssueSeverity::NeedsAttention`]: a Deployment partly unavailable, Pods
//!   unschedulable for more than [`UNSCHEDULABLE_ATTENTION_MS`], a pending claim, an
//!   Application `OutOfSync`, a Certificate that expires within 7 days or whose renewal
//!   is overdue, a volume 90 % full.
//! - [`IssueSeverity::Watching`] (its own tab, not "Open"): an ExternalSecret late, a
//!   Certificate that expires in 7 to 30 days, an Application `Progressing` or
//!   `Suspended`, Pods unschedulable for less than [`UNSCHEDULABLE_ATTENTION_MS`].
//! - Resolved today ([`ResolvedIssue`]): an open issue that disappeared, kept in memory
//!   by the host since local midnight or since the start of the app, whichever is later.
//!   Never stored.
//!
//! Every string is a Kubernetes name, reason or kind (never translated) or a raw cluster
//! message already sanitized by the core ([`crate::text::display_safe`]). No payload
//! holds a Secret value: a Secret is a name only.

use serde::{Deserialize, Serialize};

use crate::chain::{Certainty, ChainDocument};
use crate::codes::Code;
use crate::freshness::Freshness;
use crate::key::ObjectKey;
use crate::resources::{KindList, argo, cert_manager};
use crate::time::{DurationMillis, UnixMillis};
use crate::volume_usage::{Filled, VolumeLimit};

/// Shortest time between two [`crate::Event::IssuesUpdated`] (the list is sent only
/// when it changed); also the shortest time between two recomputes.
pub const ISSUES_INTERVAL_MS: DurationMillis = 5_000;

/// Longest time between two recomputes while nothing changed: some states change with
/// time alone (an ExternalSecret becomes late, a Pod unschedulable for 5 minutes needs
/// attention, a Certificate gets closer to its end).
pub const ISSUES_REFRESH_MS: DurationMillis = 60_000;

/// Most open issues (Critical and Needs attention) in [`IssueList::open`].
pub const ISSUES_MAX_OPEN: usize = 100;

/// Places of [`IssueList::open`] kept for the Needs attention issues when there are
/// that many: a cluster with more than [`ISSUES_MAX_OPEN`] Critical issues still shows
/// its Needs attention group. The Critical issues take the other places, the Needs
/// attention issues those the Critical ones leave.
pub const ISSUES_MIN_NEEDS_ATTENTION: usize = 25;

/// Most watched issues in [`IssueList::watching`].
pub const ISSUES_MAX_WATCHING: usize = 50;

/// Most resolved issues in [`IssueList::resolved`].
pub const ISSUES_MAX_RESOLVED: usize = 50;

/// Most affected objects named in [`Affected::sample`].
pub const ISSUE_MAX_SAMPLE: usize = 20;

/// Most "Why?" chains computed per recompute (phase 2).
pub const ISSUES_MAX_CHAINS: usize = 64;

/// Pods unschedulable for longer need attention; before, they are watched.
pub const UNSCHEDULABLE_ATTENTION_MS: DurationMillis = 5 * 60_000;

/// Longest message of an [`IssueObject`], in characters (a longer one is cut).
pub const ISSUE_MESSAGE_MAX_CHARS: usize = 600;

/// The stable identity of an issue: the kind, namespace and name of its root-cause
/// object, and its reason (`Deployment:checkout/checkout-api#crash_loop_back_off`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IssueId(pub String);

impl IssueId {
    /// The id of the issue of `reason` on the object `key` of Kubernetes kind `kind`.
    pub fn new(kind: &str, key: &ObjectKey, reason: IssueReason) -> IssueId {
        IssueId(format!(
            "{kind}:{}/{}#{}",
            key.namespace.as_deref().unwrap_or_default(),
            key.name,
            reason.as_str()
        ))
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How bad an issue is. The derived order is the severity order:
/// `Watching < NeedsAttention < Critical`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    /// To keep an eye on (the "Watching" tab).
    #[default]
    Watching,
    /// Needs attention soon ("Open").
    NeedsAttention,
    /// Breaks something now ("Open").
    Critical,
}

impl IssueSeverity {
    /// Whether the issue is in the "Open" tab (Critical or Needs attention).
    pub fn is_open(self) -> bool {
        self != IssueSeverity::Watching
    }
}

/// The section of the sidebar the kind of the root cause belongs to (the "area" column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueArea {
    /// ExternalSecrets, SecretStores, ClusterSecretStores.
    ExternalSecrets,
    /// Pods and their owners (Deployments, ReplicaSets, StatefulSets, Jobs, ...).
    Workloads,
    /// Secrets and ConfigMaps (a merged issue whose certain cause is one of them).
    Configuration,
    /// Argo CD Applications.
    ArgoCd,
    /// cert-manager Certificates.
    CertManager,
    /// Nodes.
    Cluster,
    /// PersistentVolumeClaims.
    Storage,
}

/// What the problem is: it chooses the title sentence of the UI (one catalog sentence
/// per reason, with the names and numbers of the issue).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueReason {
    /// A store not ready whose message is an access denial, provider known
    /// ([`IssueFacts::provider`]): "{provider} denies the {name} SecretStore".
    SecretStoreDenied,
    /// A store not ready: "The {name} SecretStore is not ready".
    SecretStoreNotReady,
    /// An ExternalSecret with `Ready=False`: "{name} cannot sync".
    ExternalSecretFailing,
    /// An ExternalSecret whose last sync is older than twice its refresh interval
    /// (watched; [`IssueFacts::last_sync_at`]).
    ExternalSecretLate,
    /// Pods in `CrashLoopBackOff`: "{name} is crash-looping".
    CrashLoopBackOff,
    /// Pods in `ImagePullBackOff`, `ErrImagePull` or `InvalidImageName`: "{name} cannot
    /// pull its image".
    ImagePull,
    /// Pods whose container cannot start (`CreateContainerConfigError`,
    /// `CreateContainerError`, `RunContainerError`): "{name} cannot start: {reason}"
    /// ([`IssueObject::state`] is the kubelet reason).
    CannotStart,
    /// Pods whose container ended in `OOMKilled` or `Error` ([`IssueObject::state`]).
    ContainerFailed,
    /// Pods evicted by the kubelet.
    Evicted,
    /// Pods `Pending` with `PodScheduled=False` (`Unschedulable`): "{name} cannot be
    /// scheduled".
    Unschedulable,
    /// A Deployment with unavailable replicas ([`IssueFacts::replicas`]): "{name} has {n}
    /// unavailable replicas".
    DeploymentUnavailable,
    /// A Node `NotReady` or `Unknown`: "Node {name} is NotReady".
    NodeNotReady,
    /// A PersistentVolumeClaim `Pending`: "{name} is waiting for a volume".
    ClaimPending,
    /// The volume of a PersistentVolumeClaim is nearly full ([`IssueFacts::volume`]): "{name} is
    /// {percent} full".
    VolumeNearlyFull,
    /// A Certificate with `Ready` not `True` (not expired): "{name} cannot renew".
    CertificateNotReady,
    /// The same for one that was never issued: "{name} cannot be issued".
    CertificateNeverIssued,
    /// A ready Certificate within 7 days of its end whose renewal time passed: "{name}
    /// cannot renew".
    CertificateRenewalOverdue,
    /// A Certificate past its `notAfter`: "{name} expired".
    CertificateExpired,
    /// A ready Certificate that ends within 30 days ([`IssueFacts::expires_at`]): "{name}
    /// expires in {duration}".
    CertificateExpiring,
    /// An Application `Degraded`: "{name} is Degraded".
    ApplicationDegraded,
    /// An Application `Missing`: "{name} is Missing".
    ApplicationMissing,
    /// An Application `OutOfSync` (and healthy): "{name} is OutOfSync".
    ApplicationOutOfSync,
    /// An Application `Progressing` (watched).
    ApplicationProgressing,
    /// An Application `Suspended` (watched).
    ApplicationSuspended,
    /// An object that does not go away long after its deletion was asked for (watched;
    /// [`crate::deletion`]): "{name} is stuck in Terminating".
    StuckDeletion,
    /// A merged issue whose certain cause is not an issue of its own (a Secret, a
    /// ConfigMap): the title is the cause sentence of the chain rule
    /// ([`IssueFacts::chain_rule`] with [`IssueFacts::chain_params`]), the one the cause
    /// banner and the "Why?" use.
    ChainCause,
    /// A reason this build does not know (a newer host).
    #[serde(other)]
    Unknown,
}

impl IssueReason {
    /// The stable string form (its serde form).
    pub fn as_str(self) -> &'static str {
        match self {
            IssueReason::SecretStoreDenied => "secret_store_denied",
            IssueReason::SecretStoreNotReady => "secret_store_not_ready",
            IssueReason::ExternalSecretFailing => "external_secret_failing",
            IssueReason::ExternalSecretLate => "external_secret_late",
            IssueReason::CrashLoopBackOff => "crash_loop_back_off",
            IssueReason::ImagePull => "image_pull",
            IssueReason::CannotStart => "cannot_start",
            IssueReason::ContainerFailed => "container_failed",
            IssueReason::Evicted => "evicted",
            IssueReason::Unschedulable => "unschedulable",
            IssueReason::DeploymentUnavailable => "deployment_unavailable",
            IssueReason::NodeNotReady => "node_not_ready",
            IssueReason::ClaimPending => "claim_pending",
            IssueReason::VolumeNearlyFull => "volume_nearly_full",
            IssueReason::CertificateNotReady => "certificate_not_ready",
            IssueReason::CertificateNeverIssued => "certificate_never_issued",
            IssueReason::CertificateRenewalOverdue => "certificate_renewal_overdue",
            IssueReason::CertificateExpired => "certificate_expired",
            IssueReason::CertificateExpiring => "certificate_expiring",
            IssueReason::ApplicationDegraded => "application_degraded",
            IssueReason::ApplicationMissing => "application_missing",
            IssueReason::ApplicationOutOfSync => "application_out_of_sync",
            IssueReason::ApplicationProgressing => "application_progressing",
            IssueReason::ApplicationSuspended => "application_suspended",
            IssueReason::StuckDeletion => "stuck_deletion",
            IssueReason::ChainCause => "chain_cause",
            IssueReason::Unknown => "unknown",
        }
    }
}

/// The root-cause object of an issue, as the pane draws it ("Root cause", and the
/// one-node "Why?" of the kinds the chain does not cover).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueObject {
    /// Its key: an engine kind (`SecretStore`, `ExternalSecret`, `Pod` for a Pod
    /// without owner, `Secret`), or [`crate::Kind::Resource`] for the kinds of the
    /// generic browser (Deployment, ReplicaSet, StatefulSet, DaemonSet, Job, Node,
    /// PersistentVolumeClaim, Application, Certificate), so that "Open" opens its detail;
    /// [`crate::Kind::Owner`] for an owner kind the app cannot open (a custom
    /// controller).
    pub key: ObjectKey,
    /// The Kubernetes kind (`Deployment`, `SecretStore`), never translated.
    pub kind: String,
    /// Its state as the cluster spells it: the kubelet reason of the failing Pods
    /// (`CrashLoopBackOff`, `CreateContainerConfigError`), the `Ready` reason of an ESO
    /// object (`SecretSyncedError`, `ValidationFailed`), `NotReady` (Node), `Pending`
    /// (claim), the sync or health status of an Application (`OutOfSync`, `Degraded`),
    /// the `Ready` status of a Certificate (`False`), `available/desired` of a
    /// Deployment (`1/3`).
    pub state: Option<String>,
    /// One raw message from the cluster (kubelet message, condition message, the
    /// `Status` column of a Certificate), sanitized and cut at
    /// [`ISSUE_MESSAGE_MAX_CHARS`]; `None` when the source has none (an Application
    /// read from its table).
    pub message: Option<String>,
    /// The time of the message (`lastTransitionTime`), if known.
    pub message_at: Option<UnixMillis>,
}

/// `available` of `desired` replicas of a Deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReplicaCount {
    /// Desired replicas (the right part of the `Ready` column).
    pub desired: u32,
    /// Available replicas (the `Available` column).
    pub available: u32,
}

impl ReplicaCount {
    /// Desired minus available: the "{n}" of "{name} has {n} unavailable replicas".
    pub fn unavailable(&self) -> u32 {
        self.desired.saturating_sub(self.available)
    }
}

/// What a volume nearly full is out of: its bytes or its inodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeFill {
    /// The fuller of the two.
    pub limit: VolumeLimit,
    /// How much of it.
    pub filled: Filled,
}

/// The numbers and names a title, the eyebrow or the one-node "Why?" needs, besides the
/// cause object. Every field is optional: only the reason of the issue sets its own.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IssueFacts {
    /// The provider of a store as ESO names it (`vault`, `aws`, `kubernetes`), never its
    /// configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Replicas of a Deployment (from the Deployments reading, also on a Pod group
    /// folded into a Deployment the reading lists).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replicas: Option<ReplicaCount>,
    /// The last successful sync of an ExternalSecret (`refreshTime`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sync_at: Option<UnixMillis>,
    /// `notAfter` of a Certificate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<UnixMillis>,
    /// `renewalTime` of a Certificate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renewal_at: Option<UnixMillis>,
    /// The Secret of a Certificate (`spec.secretName`, its `Secret` column).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// The sync status of an Application (`Synced`, `OutOfSync`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync: Option<String>,
    /// The health status of an Application (`Healthy`, `Degraded`, `Missing`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<String>,
    /// How full the volume of a claim is. Only here: [`IssueObject::state`] and
    /// [`IssueObject::message`], which the assistant reads, never say it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<VolumeFill>,
    /// The chain rule of the cause of a [`IssueReason::ChainCause`] issue (a `rule.*`
    /// code), for its title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain_rule: Option<Code>,
    /// The parameters of that rule sentence (the cause node's parameters).
    #[serde(skip_serializing_if = "crate::codes::Params::is_empty")]
    pub chain_params: crate::codes::Params,
}

/// How many objects of one kind an issue affects, in one state ("3 Pods can't start").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffectedPart {
    /// The Kubernetes kind (`Pod`, `ExternalSecret`, `Secret`), never translated.
    pub kind: String,
    /// What they suffer from, when they fail themselves (`CannotStart` for Pods that
    /// cannot start, `ExternalSecretFailing`); `None` for an object that is only on the
    /// path of the chain (a Secret written by a failing ExternalSecret).
    pub reason: Option<IssueReason>,
    /// How many.
    pub count: u32,
}

/// The objects an issue affects: the failing Pods of a group, the failing
/// ExternalSecrets of a store, the members' objects and the objects between the cause
/// and each start of a merged issue. The root cause counts only when nothing else is
/// affected (an Application, a Node, a Deployment of the readings, an ExternalSecret
/// alone, a store without failing dependant); a Certificate counts with its Secret.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Affected {
    /// Every affected object ("6 affected").
    pub count: u32,
    /// The first ones (kind, then namespace and name), at most [`ISSUE_MAX_SAMPLE`].
    pub sample: Vec<ObjectKey>,
    /// The count by kind and state, Pods first, then the largest; the first part gives
    /// the short breakdown of the pane ("3 Pods can't start").
    pub breakdown: Vec<AffectedPart>,
}

/// The cause the main track of an issue's chain ends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainCause {
    /// The cause object.
    pub object: ObjectKey,
    /// Certain causes merge issues; a probable one never does ("Probable cause").
    pub certainty: Certainty,
    /// The rule of the main track (a `rule.*` code).
    pub rule: Code,
}

/// One problem of the cluster: one row of the list and the content of its pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// Its stable identity.
    pub id: IssueId,
    /// How bad it is.
    pub severity: IssueSeverity,
    /// What it is (the title sentence).
    pub reason: IssueReason,
    /// The sidebar section of the kind of its root cause.
    pub area: IssueArea,
    /// The root-cause object.
    pub cause: IssueObject,
    /// The numbers of the title and of the one-node "Why?".
    pub facts: IssueFacts,
    /// The earliest known start: a condition transition, the first failure, the first
    /// timestamp of a Warning Event naming one of its objects.
    pub since: Option<UnixMillis>,
    /// `since` is only when this app first saw the problem: the cluster gives no time
    /// for it (a Deployment, a Node or an Application read from a table).
    pub since_observed: bool,
    /// The objects it affects.
    pub affected: Affected,
    /// Occurrences of the Warning Events naming its cause or an affected object.
    pub warnings: u32,
    /// The phase-1 issues merged into this one (phase 2), sorted; empty for an issue that
    /// was not merged.
    pub members: Vec<IssueId>,
    /// The cached "Why?" chain of its representative (a Pod or an ExternalSecret), for
    /// the pane; `None` for a cause the chain does not cover (Deployment, Node, claim,
    /// Application, Certificate, a store alone) or before phase 2 reached it.
    pub chain: Option<Box<ChainDocument>>,
    /// Where the main track of that chain ends; `None` without a chain or without a
    /// track.
    pub chain_cause: Option<ChainCause>,
}

/// An issue that was open and is no more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedIssue {
    /// The issue as it was last seen (without its chain).
    pub issue: Issue,
    /// When it disappeared ("cleared at HH:MM").
    pub cleared_at: UnixMillis,
    /// `cleared_at` minus `since` ("lasted 2h 41m"), when `since` is known.
    pub lasted: Option<DurationMillis>,
}

/// A source of the list that could not be read (the quiet line under the list:
/// "Can't read Argo CD Applications: forbidden").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSource {
    /// The Pod watch.
    Pods,
    /// The ExternalSecret watch.
    ExternalSecrets,
    /// The SecretStore watch.
    SecretStores,
    /// The Deployments reading.
    Deployments,
    /// The Nodes reading.
    Nodes,
    /// The PersistentVolumeClaims reading.
    PersistentVolumeClaims,
    /// The Argo CD Applications reading.
    Applications,
    /// The cert-manager Certificates reading.
    Certificates,
}

impl IssueSource {
    /// Whether the cluster serves its kind in the version that the app reads: elsewhere it never
    /// answers. Those that every cluster has, and the ones the engine follows, always are.
    pub fn is_served(self, kinds: &KindList) -> bool {
        let (id, version) = match self {
            IssueSource::Applications => (argo::applications(), argo::VERSION),
            IssueSource::Certificates => (cert_manager::certificates(), cert_manager::VERSION),
            _ => return true,
        };
        kinds.get(id).is_some_and(|kind| kind.version == version)
    }
}

/// The number of issues of each tab, all of them (the list sends the first ones only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IssueCounts {
    /// Critical issues.
    pub critical: u32,
    /// Issues that need attention.
    pub needs_attention: u32,
    /// Watched issues.
    pub watching: u32,
    /// Issues resolved today.
    pub resolved: u32,
}

impl IssueCounts {
    /// "Open n": Critical and Needs attention.
    pub fn open(&self) -> u32 {
        self.critical + self.needs_attention
    }
}

/// What the Issues screen shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueList {
    /// When it was computed (host clock).
    pub at: UnixMillis,
    /// Freshness of the Pod watch: [`Freshness::Untracked`] while no Pod list was read (not
    /// connected, first data not there yet or failed: [`IssueList::awaits_pods`]).
    pub pods: Freshness,
    /// The size of each tab.
    pub counts: IssueCounts,
    /// Critical then Needs attention issues; inside each severity, most affected first,
    /// then the oldest `since`, then by id. At most [`ISSUES_MAX_OPEN`], of which at
    /// least [`ISSUES_MIN_NEEDS_ATTENTION`] Needs attention issues when there are that
    /// many (each group says its own "and n more": its count in `counts` minus its
    /// issues here).
    pub open: Vec<Issue>,
    /// Open issues not in `open`.
    pub more_open: u32,
    /// The watched issues, in the same order. At most [`ISSUES_MAX_WATCHING`].
    pub watching: Vec<Issue>,
    /// Watched issues not in `watching`.
    pub more_watching: u32,
    /// Issues resolved today, last cleared first. At most [`ISSUES_MAX_RESOLVED`]
    /// ("and n more": `counts.resolved` minus their number).
    pub resolved: Vec<ResolvedIssue>,
    /// Since when resolved issues are kept: local midnight or the start of the app,
    /// whichever is later.
    pub resolved_since: UnixMillis,
    /// The sources refused with a 403 (watch or reading): their issues are missing.
    pub unreadable: Vec<IssueSource>,
    /// The sources that could not be read for another reason: their issues are missing too.
    #[serde(default)]
    pub failed: Vec<IssueSource>,
    /// The sources that had not answered when the list was made: it says nothing of them. A
    /// kind the cluster does not serve may stay here.
    #[serde(default)]
    pub unanswered: Vec<IssueSource>,
}

impl IssueList {
    /// An empty list at `at` (nothing read yet).
    pub fn empty(at: UnixMillis) -> Self {
        IssueList {
            at,
            pods: Freshness::Untracked,
            counts: IssueCounts::default(),
            open: Vec::new(),
            more_open: 0,
            watching: Vec::new(),
            more_watching: 0,
            resolved: Vec::new(),
            resolved_since: at,
            unreadable: Vec::new(),
            failed: Vec::new(),
            unanswered: Vec::new(),
        }
    }

    /// Whether the Pods are still to come: none was read, and one of their lists has not
    /// answered (the skeleton rows).
    pub fn awaits_pods(&self) -> bool {
        self.pods == Freshness::Untracked && !self.pods_failed()
    }

    /// Whether every list of Pods has answered and none was read, one of them for another
    /// reason than a missing right.
    pub fn pods_failed(&self) -> bool {
        matches!(
            self.pods,
            Freshness::Untracked | Freshness::Forbidden { .. }
        ) && self.failed.contains(&IssueSource::Pods)
            && !self.unanswered.contains(&IssueSource::Pods)
    }

    /// The issue of `id`, open or watched.
    pub fn issue(&self, id: &IssueId) -> Option<&Issue> {
        self.open
            .iter()
            .chain(&self.watching)
            .find(|issue| &issue.id == id)
    }
}

/// The order of the list: severity (worst first), most affected, oldest `since` (an
/// unknown one last), then id.
pub fn issue_order(first: &Issue, second: &Issue) -> std::cmp::Ordering {
    second
        .severity
        .cmp(&first.severity)
        .then_with(|| second.affected.count.cmp(&first.affected.count))
        .then_with(|| match (first.since, second.since) {
            (Some(first), Some(second)) => first.cmp(&second),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        })
        .then_with(|| first.id.cmp(&second.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Kind;

    fn issue(id: &str, severity: IssueSeverity, affected: u32, since: Option<i64>) -> Issue {
        Issue {
            id: IssueId(id.to_string()),
            severity,
            reason: IssueReason::CrashLoopBackOff,
            area: IssueArea::Workloads,
            cause: IssueObject {
                key: ObjectKey::namespaced(Kind::Pod, "web", id),
                kind: "Pod".to_string(),
                state: Some("CrashLoopBackOff".to_string()),
                message: None,
                message_at: None,
            },
            facts: IssueFacts::default(),
            since,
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

    #[test]
    fn ids_name_the_cause_and_the_reason() {
        let key = ObjectKey::namespaced(Kind::SecretStore, "payments", "vault-backend");
        assert_eq!(
            IssueId::new("SecretStore", &key, IssueReason::SecretStoreDenied).as_str(),
            "SecretStore:payments/vault-backend#secret_store_denied"
        );
        let node = ObjectKey::cluster(Kind::Pod, "node-a");
        assert_eq!(
            IssueId::new("Node", &node, IssueReason::NodeNotReady).as_str(),
            "Node:/node-a#node_not_ready"
        );
    }

    #[test]
    fn the_order_is_severity_then_affected_then_age() {
        let mut issues = [
            issue("d", IssueSeverity::NeedsAttention, 17, Some(10)),
            issue("c", IssueSeverity::Critical, 4, Some(5)),
            issue("b", IssueSeverity::Critical, 6, Some(20)),
            issue("e", IssueSeverity::Critical, 4, None),
            issue("a", IssueSeverity::Critical, 4, Some(1)),
        ];
        issues.sort_by(issue_order);
        let ids: Vec<&str> = issues.iter().map(|issue| issue.id.as_str()).collect();
        assert_eq!(ids, ["b", "a", "c", "e", "d"]);
        assert!(IssueSeverity::Critical > IssueSeverity::NeedsAttention);
        assert!(!IssueSeverity::Watching.is_open());
    }

    #[test]
    fn a_list_round_trips_and_unknown_reasons_are_read() {
        let mut list = IssueList::empty(100);
        list.open
            .push(issue("a", IssueSeverity::Critical, 1, Some(1)));
        list.counts.critical = 1;
        let json = serde_json::to_string(&list).unwrap_or_default();
        assert_eq!(serde_json::from_str::<IssueList>(&json).ok(), Some(list));
        let reason: IssueReason =
            serde_json::from_str(r#""reason_from_the_future""#).unwrap_or(IssueReason::ImagePull);
        assert_eq!(reason, IssueReason::Unknown);
        assert_eq!(
            serde_json::to_string(&IssueReason::CannotStart).unwrap_or_default(),
            format!("\"{}\"", IssueReason::CannotStart.as_str())
        );
    }

    #[test]
    fn replicas_count_the_unavailable_ones() {
        let replicas = ReplicaCount {
            desired: 6,
            available: 2,
        };
        assert_eq!(replicas.unavailable(), 4);
        assert_eq!(ReplicaCount::default().unavailable(), 0);
    }
}
