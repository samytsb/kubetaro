//! One reading of a cluster that is not open, for the page "All my clusters" (Z1 to Z12 of
//! `docs/behaviour.md`).
//!
//! These types stay in memory: nothing of them is written to the disk, to a log, to what
//! changed, nor sent to the assistant. They have no `Serialize` for that reason, and their
//! `Debug` only counts.

use std::fmt;

use crate::issues::Issue;
use crate::time::UnixMillis;
pub use crate::upgrade::GapWhy;

/// The problems of a cluster the page shows in words.
pub const CLUSTER_WORST: usize = 3;

/// What a reading looks at. The order is the one of the sentence that says what is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClusterPart {
    /// The Nodes.
    Nodes,
    /// The Pods.
    Pods,
    /// The Deployments.
    Deployments,
    /// The PersistentVolumeClaims.
    PersistentVolumeClaims,
    /// The Namespaces, for those that do not go away.
    Namespaces,
    /// The ExternalSecrets.
    ExternalSecrets,
    /// The SecretStores and the ClusterSecretStores.
    SecretStores,
    /// The Applications of Argo CD.
    Applications,
    /// The Certificates of cert-manager.
    Certificates,
}

/// Something the reading does not know: its problems are not in the count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterGap {
    /// What.
    pub part: ClusterPart,
    /// Why.
    pub why: GapWhy,
    /// The namespaces it was read in all the same, when the account may not list the whole
    /// cluster.
    pub within: Vec<String>,
}

/// The Nodes of a cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClusterNodes {
    /// All of them.
    pub total: u32,
    /// Those that are not ready.
    pub not_ready: u32,
}

/// What one reading of a cluster says.
#[derive(Clone, PartialEq, Eq)]
pub struct ClusterReading {
    /// When it ended.
    pub at: UnixMillis,
    /// The version of the API server, as it writes it.
    pub version: Option<String>,
    /// Its Nodes. `None`: not known.
    pub nodes: Option<ClusterNodes>,
    /// The critical problems.
    pub critical: u32,
    /// Those that need attention.
    pub attention: u32,
    /// The worst, at most [`CLUSTER_WORST`], in the order of the page "Issues", without their
    /// chain.
    pub worst: Vec<Issue>,
    /// What it does not know, in the order of [`ClusterPart`].
    pub gaps: Vec<ClusterGap>,
    /// Nothing at all could be read: the numbers say nothing.
    pub blank: bool,
}

impl ClusterReading {
    /// The problems the page counts.
    pub fn problems(&self) -> u32 {
        self.critical + self.attention
    }

    /// Everything was read.
    pub fn whole(&self) -> bool {
        self.gaps.is_empty()
    }

    /// Everything was read, and nothing is wrong: the only case where the page says so.
    pub fn quiet(&self) -> bool {
        self.whole() && self.problems() == 0
    }
}

impl fmt::Debug for ClusterReading {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "ClusterReading({} critical, {} attention, {} gaps)",
            self.critical,
            self.attention,
            self.gaps.len()
        )
    }
}
