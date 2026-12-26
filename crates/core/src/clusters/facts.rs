//! What a reading holds, and what it says of the cluster.

use kd_api::clusters::{CLUSTER_WORST, ClusterGap, ClusterNodes, ClusterPart, ClusterReading};
use kd_api::issues::{Issue, IssueSeverity, issue_order};
use kd_api::overview::{DeletingObject, KindReadings};
use kd_api::{Kind, UnixMillis};

use crate::issues::deletion::stuck_issues;
use crate::issues::{ChainCache, Draft, merge, phase_one};
use crate::model::State;

/// What one reading of a cluster found.
#[derive(Default)]
pub struct ClusterFacts {
    pub(super) version: Option<String>,
    pub(super) state: State,
    pub(super) readings: KindReadings,
    /// The Namespaces that are being deleted.
    pub(super) namespaces: Vec<DeletingObject>,
    /// What is not known, in order, one entry for a part.
    pub(super) gaps: Vec<ClusterGap>,
    /// Parts that were asked for.
    pub(super) asked: usize,
}

impl std::fmt::Debug for ClusterFacts {
    /// Counts: it holds what a cluster holds.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pods = self.state.pods.len();
        write!(
            formatter,
            "ClusterFacts({pods} Pods, {} gaps)",
            self.gaps.len()
        )
    }
}

impl ClusterFacts {
    /// Every problem before the merges, as the live session finds them at `now`.
    pub(super) fn drafts(&self, now: UnixMillis) -> Vec<Draft> {
        let mut drafts = phase_one(&self.state, &self.readings, now);
        drafts.extend(stuck_issues(
            &self.state,
            &self.readings,
            &self.namespaces,
            now,
        ));
        drafts
    }

    /// Every problem at `now`, the worst first. The live session computes a few chains at each
    /// of its passes, until none is left: this computes them all.
    pub(super) fn issues(&self, now: UnixMillis) -> Vec<Issue> {
        let drafts = self.drafts(now);
        let (drafts, _) = merge(drafts, &self.state, &mut ChainCache::new(), usize::MAX, now);
        let mut issues: Vec<Issue> = drafts.into_iter().map(Draft::finish).collect();
        issues.sort_by(issue_order);
        issues
    }

    /// What the page shows of the cluster at `now`.
    pub fn reading(&self, now: UnixMillis) -> ClusterReading {
        let mut issues = self.issues(now);
        let count = |severity: IssueSeverity| {
            let found = issues.iter().filter(|issue| issue.severity == severity);
            u32::try_from(found.count()).unwrap_or(u32::MAX)
        };
        let critical = count(IssueSeverity::Critical);
        let attention = count(IssueSeverity::NeedsAttention);
        issues.retain(|issue| issue.severity.is_open());
        issues.truncate(CLUSTER_WORST);
        for issue in &mut issues {
            issue.chain = None;
        }
        ClusterReading {
            at: now,
            version: self.version.clone(),
            nodes: self.readings.nodes.value().map(|nodes| ClusterNodes {
                total: nodes.total(),
                not_ready: nodes.not_ready,
            }),
            critical,
            attention,
            worst: issues,
            gaps: self.gaps.clone(),
            blank: self.blank(),
        }
    }

    /// Whether not one part gave anything.
    fn blank(&self) -> bool {
        let lost = self
            .gaps
            .iter()
            .filter(|gap| gap.within.is_empty() && !self.holds(gap.part));
        lost.count() >= self.asked
    }

    /// Whether something of `part` was read before its reading stopped.
    fn holds(&self, part: ClusterPart) -> bool {
        match part {
            ClusterPart::Pods => !self.state.pods.is_empty(),
            ClusterPart::ExternalSecrets => !self.state.external_secrets.is_empty(),
            ClusterPart::SecretStores => {
                let stores = [Kind::SecretStore, Kind::ClusterSecretStore];
                let live = |kind| self.state.freshness_for(kind, None).is_live();
                !self.state.secret_stores.is_empty() || stores.into_iter().any(live)
            }
            ClusterPart::Nodes => self.readings.nodes.value().is_some(),
            ClusterPart::Deployments => self.readings.deployments.value().is_some(),
            ClusterPart::PersistentVolumeClaims => {
                self.readings.persistent_volume_claims.value().is_some()
            }
            ClusterPart::Applications => self.readings.applications.value().is_some(),
            ClusterPart::Certificates => self.readings.certificates.value().is_some(),
            ClusterPart::Namespaces => !self.namespaces.is_empty(),
        }
    }
}
