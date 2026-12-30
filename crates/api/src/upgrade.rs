//! The page "Before an upgrade": what to settle before the cluster goes to another version of
//! Kubernetes (U1 to U9 of `docs/behaviour.md`).
//!
//! # What the UI sends and receives
//!
//! - [`crate::Command::AskUpgrade`] opens the page, or picks another target. The host reads the
//!   cluster when it has nothing, or something old, and answers with
//!   [`crate::Event::UpgradeUpdated`] (an [`UpgradeReport`]): once at once, with what it is
//!   doing, then each time a part of the reading ends.
//! - [`crate::Command::RefreshUpgrade`] reads again.
//! - [`crate::Command::ReadUpgradeManifests`] reads the manifests of the Helm releases: they are
//!   in Secrets, so only a click asks for them.
//! - [`crate::Command::LeaveUpgrade`] stops what is being read: the page is closed.
//!
//! # What an answer is
//!
//! Facts of the cluster, each with how sure it is ([`Finding::sure`]), and what could not be
//! read ([`UpgradeGap`]). Nothing here says that an upgrade can start.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::time::UnixMillis;

/// The most objects of one list of the report. [`ObjectList::total`] counts them all.
pub const UPGRADE_MAX_OBJECTS: usize = 200;

/// The most findings of one section. [`Findings::total`] counts them all.
pub const UPGRADE_MAX_FINDINGS: usize = 200;

/// A minor version of Kubernetes: `1.32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Minor(pub u32);

impl Minor {
    /// The minor version of `v1.31.4`, `v1.34.1-eks-113cf36` or `1.34.1+k3s1`.
    pub fn parse(version: &str) -> Option<Minor> {
        let version = version.trim();
        let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
        if parts.next() != Some("1") {
            return None;
        }
        // GKE and EKS once wrote `23+`.
        let minor = parts.next()?;
        let digits = minor
            .find(|c: char| !c.is_ascii_digit())
            .map_or(minor, |end| &minor[..end]);
        digits.parse().ok().map(Minor)
    }

    /// The one after it.
    pub fn next(self) -> Minor {
        Minor(self.0.saturating_add(1))
    }
}

impl fmt::Display for Minor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "1.{}", self.0)
    }
}

/// A version of an API that a version of Kubernetes stops serving.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RemovedApi {
    /// The first version of Kubernetes without it.
    pub removed_in: Minor,
    /// `FlowSchema`.
    pub kind: String,
    /// `flowcontrol.apiserver.k8s.io/v1beta3`.
    pub api_version: String,
    /// What to use instead.
    pub replacement: Option<Replacement>,
}

/// What replaces a version of an API.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Replacement {
    /// `flowcontrol.apiserver.k8s.io/v1`.
    pub api_version: String,
    /// The first version of Kubernetes that serves it.
    pub since: Minor,
}

/// Objects, cut at [`UPGRADE_MAX_OBJECTS`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ObjectList {
    /// How many there are.
    pub total: usize,
    /// The first ones, by namespace and name.
    pub objects: Vec<ObjectKey>,
}

/// Findings, cut at [`UPGRADE_MAX_FINDINGS`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Findings {
    /// How many are sure.
    pub sure: usize,
    /// How many are to check.
    pub to_check: usize,
    /// The first ones, the sure ones first.
    pub rows: Vec<Finding>,
}

impl Findings {
    /// How many there are.
    pub fn total(&self) -> usize {
        self.sure + self.to_check
    }
}

/// Something to settle, or to check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// Whether the cluster proves it. If not, it is something to check.
    pub sure: bool,
    /// The Kubernetes kind of its objects (`PodDisruptionBudget`), empty when it has none.
    pub kind: String,
    /// What it is about. Empty: the cluster does not say (a client of an API).
    pub about: ObjectList,
    /// The Nodes it holds, sorted.
    pub nodes: Vec<String>,
    /// What it is.
    pub what: FindingWhat,
}

/// What a finding says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingWhat {
    /// Nodes whose kubelet is older than what an API server of the target accepts.
    KubeletsTooOld {
        /// Their version.
        minor: Minor,
        /// The oldest one accepted.
        oldest: Minor,
    },
    /// Nodes whose kubelet is newer than the target.
    KubeletsTooNew {
        /// Their version.
        minor: Minor,
    },
    /// Nodes whose version cannot be read.
    KubeletsUnknown,
    /// An object last written with the version that leaves, by this manager.
    Written {
        /// The field manager (`argocd-controller`).
        manager: String,
        /// When.
        at: Option<UnixMillis>,
    },
    /// The API server got requests for the version that leaves, since it started.
    Called,
    /// An object of a kind that leaves without a replacement.
    KindLeaves,
    /// The manifest of a Helm release names the version that leaves.
    InManifest {
        /// The revision read.
        revision: u32,
    },
    /// A budget that needs every Pod it covers: it never lets one go.
    BudgetNever {
        /// The Pods it needs.
        needs: u32,
        /// The Pods it covers.
        covers: u32,
    },
    /// A budget that lets no Pod go now.
    BudgetWaits {
        /// The Pods it needs.
        needs: u32,
        /// The ones that are ready.
        ready: u32,
        /// How many more must be ready for one to go.
        more: u32,
    },
    /// A budget Kubernetes cannot work out: it lets no Pod go.
    BudgetFailed,
    /// A budget Kubernetes has not read since its last change.
    BudgetUnread,
    /// Pods in several budgets: Kubernetes refuses to evict them.
    SeveralBudgets {
        /// Their names.
        budgets: Vec<String>,
    },
    /// A Pod without a controller: the drain stops, and nothing makes it again.
    NoController,
    /// A Pod whose volume is tied to its Node.
    NodeVolume,
    /// A webhook that refuses what it cannot check, without a ready Pod behind it.
    WebhookDown {
        /// Their names, of the same configuration and the same Service.
        names: Vec<String>,
        /// What it is asked about (`pods`, `deployments`), `*` for everything.
        resources: Vec<String>,
        /// Its Service, `namespace/name`.
        service: String,
    },
}

/// The Nodes of one kubelet version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kubelets {
    /// The version.
    pub minor: Minor,
    /// How many Nodes have it.
    pub nodes: usize,
    /// Whether an API server of the target accepts it.
    pub accepted: bool,
}

/// The versions of the cluster against the target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionsCheck {
    /// The oldest kubelet an API server of the target accepts.
    pub oldest: Minor,
    /// The Nodes by version, the oldest first. `None`: the Nodes could not be read.
    pub kubelets: Option<Vec<Kubelets>>,
    /// The Nodes to settle first.
    pub findings: Findings,
}

/// A version of an API that leaves on the way to the target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiCheck {
    /// The version.
    pub api: RemovedApi,
    /// Whether the cluster serves it. When it does not, nobody uses it.
    pub served: bool,
    /// Who uses it, as far as the cluster can say.
    pub findings: Findings,
}

/// The APIs that leave.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApisCheck {
    /// What the cluster serves is known.
    pub known: bool,
    /// Each version that leaves, in the order they leave.
    pub apis: Vec<ApiCheck>,
    /// The counter of the calls to the deprecated APIs is still being read.
    pub reading_calls: bool,
}

/// What a drain of the Nodes will meet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DrainCheck {
    /// What stops it.
    pub findings: Findings,
    /// The budgets that let a Pod go. `None`: not known.
    pub budgets_open: Option<usize>,
    /// The Pods were read, so a Pod without a controller would be in the findings.
    pub pods_read: bool,
    /// The workloads with one replica: they stop while their Pod moves.
    pub single: ObjectList,
    /// The Pods with an `emptyDir`: what it holds is lost.
    pub empty_dirs: ObjectList,
}

/// The admission webhooks that refuse what they cannot check.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WebhooksCheck {
    /// The ones with no ready Pod.
    pub findings: Findings,
    /// How many have one. `None`: not known.
    pub answering: Option<usize>,
    /// How many are outside of the cluster: the app cannot tell if they answer.
    pub outside: usize,
}

/// What the manifests of the Helm releases name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReleasesCheck {
    /// How many releases there are. `None`: not known.
    pub total: Option<usize>,
    /// The manifests are being read.
    pub reading: bool,
    /// What was read, once the user asked for it.
    pub read: Option<ManifestsRead>,
}

/// What the manifests say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestsRead {
    /// When they were read.
    pub at: UnixMillis,
    /// How many were read.
    pub count: usize,
    /// How many could not be.
    pub failed: usize,
    /// The removed APIs they name, the ones already gone too, with their releases.
    pub apis: Vec<ManifestApi>,
}

/// A removed version and the releases that name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestApi {
    /// The version.
    pub api: RemovedApi,
    /// Whether the cluster is already past its removal.
    pub gone: bool,
    /// The releases.
    pub findings: Findings,
}

/// What the page checks, for what could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpgradeRead {
    /// The version of the API server.
    Version,
    /// The Nodes and the version of their kubelet.
    Nodes,
    /// The versions of the APIs the cluster serves.
    Served,
    /// The counter of the calls to the deprecated APIs.
    Calls,
    /// The objects of a kind whose version leaves.
    Objects {
        /// `FlowSchema`.
        kind: String,
    },
    /// The Pods.
    Pods,
    /// The budgets.
    Budgets,
    /// The Deployments and the StatefulSets.
    Workloads,
    /// The volumes.
    Volumes,
    /// The admission webhooks.
    Webhooks,
    /// The addresses behind the Services of the webhooks.
    WebhookServices,
    /// The Helm releases.
    Releases,
}

/// Why something could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapWhy {
    /// The account has no right to (403).
    Forbidden,
    /// There is more than the app reads.
    TooMuch,
    /// Not read to its end in time.
    Timeout,
    /// The network: the server was out of reach, or the connection was lost.
    Unreachable,
    /// Another reason.
    Failed,
}

impl GapWhy {
    /// Whether the same read can give something at another moment.
    pub fn may_pass(self) -> bool {
        match self {
            GapWhy::Forbidden | GapWhy::TooMuch => false,
            GapWhy::Timeout | GapWhy::Unreachable | GapWhy::Failed => true,
        }
    }
}

/// Something that was not checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeGap {
    /// What.
    pub read: UpgradeRead,
    /// Why.
    pub why: GapWhy,
    /// For a refusal: the `kubectl auth can-i` that says the same.
    pub command: Option<String>,
    /// For a refusal: the account, when it is known.
    pub user: Option<String>,
}

/// What stands between the cluster and the target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpgradeAnswer {
    /// The version of the API server.
    pub current: Minor,
    /// The same, as the API server writes it (`v1.31.4-eks-7f9249a`).
    pub version: String,
    /// The version the answer is about.
    pub target: Minor,
    /// The versions that can be picked, `target` among them.
    pub targets: Vec<Minor>,
    /// The last version of Kubernetes whose removals this version of the app knows.
    pub known_until: Minor,
    /// The versions.
    pub versions: VersionsCheck,
    /// The APIs that leave.
    pub apis: ApisCheck,
    /// The drain of the Nodes.
    pub drain: DrainCheck,
    /// The admission webhooks.
    pub webhooks: WebhooksCheck,
    /// The Helm releases.
    pub releases: ReleasesCheck,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UpgradeReport {
    /// A reading is running, or about to.
    pub reading: bool,
    /// When the cluster was read.
    pub read_at: Option<UnixMillis>,
    /// What was not checked.
    pub gaps: Vec<UpgradeGap>,
    /// The answer. `None`: nothing was read yet, or not the version of the API server.
    pub answer: Option<UpgradeAnswer>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_minor_of_the_versions_of_the_hosts() {
        for (text, minor) in [
            ("v1.31.4", Some(31)),
            ("v1.34.1-eks-113cf36", Some(34)),
            ("v1.34.3-gke.1000", Some(34)),
            ("1.34.1+k3s1", Some(34)),
            ("v1.23+", Some(23)),
            ("v2.1.0", None),
            ("1", None),
            ("", None),
            ("unknown", None),
        ] {
            assert_eq!(Minor::parse(text), minor.map(Minor), "{text}");
        }
        assert_eq!(Minor(32).to_string(), "1.32");
        assert_eq!(Minor(32).next(), Minor(33));
    }
}
