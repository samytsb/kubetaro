//! What an Argo CD Application deploys, what it deployed before, and what going back to one
//! of these versions does. Everything comes from the Application object itself: its
//! `status.resources` and its `status.history`. No request is sent to fill it.
//!
//! # What is not here
//!
//! The Helm parameters and values, the variables of a plugin and of Jsonnet that a source
//! carries, in the spec and in every version of the history: they can hold a password. Only
//! the name of the tool whose settings are kept is here ([`VersionSource::settings`]). A
//! repository URL comes without the user name or the password it can carry.
//!
//! # The health of a resource
//!
//! Since its version 3.0, Argo CD does not write the health of each resource in the
//! Application unless it is told to ([`ApplicationDepth::health_written`]). A resource whose
//! health is not known has none here: it is never "Healthy" by default.

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::rows::Severity;
use crate::time::UnixMillis;

/// Most resources of one Application kept, the ones to look at first;
/// [`ApplicationDepth::more_resources`] counts the rest.
pub const MAX_RESOURCES: usize = 1_000;

/// Most versions of one Application kept, the newest first;
/// [`ApplicationDepth::more_versions`] counts the rest.
pub const MAX_VERSIONS: usize = 100;

/// What an Application deploys, and what it deployed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApplicationDepth {
    /// What its source declares (`status.resources`), the ones to look at first. The
    /// ReplicaSets and the Pods these resources make are not in it.
    pub resources: Vec<DeployedResource>,
    /// The ones not kept.
    #[serde(default)]
    pub more_resources: u32,
    /// Argo CD writes the health of each resource. False: it keeps it elsewhere
    /// (`status.resourceHealthSource: appTree`), and only its own server knows it.
    pub health_written: bool,
    /// When Argo CD compared the Application with its source last (`status.reconciledAt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compared_at: Option<UnixMillis>,
    /// The cluster it deploys to (its name, else its address), when it is not the one the
    /// Application is read from: its resources are not in the open cluster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_cluster: Option<String>,
    /// Argo CD syncs it by itself (`spec.syncPolicy.automated`): it refuses to go back.
    pub auto_sync: bool,
    /// What it deployed (`status.history`), the newest first: the full syncs that
    /// succeeded, never the failed ones, nor the syncs of some resources only.
    pub versions: Vec<DeployedVersion>,
    /// The ones not kept.
    #[serde(default)]
    pub more_versions: u32,
    /// How many versions Argo CD keeps (`spec.revisionHistoryLimit`, 10 by default).
    pub kept: u32,
}

impl ApplicationDepth {
    /// How many resources its source declares.
    pub fn resource_count(&self) -> usize {
        self.resources.len() + usize::try_from(self.more_resources).unwrap_or(usize::MAX)
    }

    /// How many versions Argo CD kept.
    pub fn version_count(&self) -> usize {
        self.versions.len() + usize::try_from(self.more_versions).unwrap_or(usize::MAX)
    }

    /// The version `id`.
    pub fn version(&self, id: u64) -> Option<&DeployedVersion> {
        self.versions.iter().find(|version| version.id == id)
    }
}

/// One resource an Application deploys.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeployedResource {
    /// Its Kubernetes kind (`Deployment`).
    pub kind: String,
    /// Its API group, empty for the core group.
    pub group: String,
    /// Its namespace; `None` for a cluster-scoped one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
    /// Its key, when it can be opened: the Application deploys to the open cluster, which
    /// serves this kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<ObjectKey>,
    /// Its sync status, as Argo CD says it (`Synced`, `OutOfSync`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<String>,
    /// Its health, as Argo CD says it (`Healthy`, `Degraded`). `None`: not known, or a kind
    /// that has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<String>,
    /// What Argo CD says of its health.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// It is a hook (`PreSync`): it runs during a sync, nothing compares it.
    #[serde(default)]
    pub hook: bool,
    /// It is no longer in the source: a sync deletes it only when it prunes.
    #[serde(default)]
    pub dropped: bool,
}

impl DeployedResource {
    /// How it goes. [`Severity::Unknown`] while its health is not known and it is in sync:
    /// the app never takes it for healthy.
    pub fn severity(&self) -> Severity {
        match (self.sync.as_deref(), self.health.as_deref()) {
            (_, Some("Degraded" | "Missing")) => Severity::Failing,
            (Some("OutOfSync"), _) | (_, Some("Suspended" | "Unknown")) => Severity::Warning,
            (_, Some("Progressing")) => Severity::Progressing,
            (_, Some("Healthy")) => Severity::Healthy,
            _ => Severity::Unknown,
        }
    }
}

/// One version an Application deployed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeployedVersion {
    /// Its number in the history (`argocd app history`).
    pub id: u64,
    /// What it deployed: one source, or several. Empty for a version written by an old Argo
    /// CD, which kept no source: it cannot come back.
    pub sources: Vec<VersionSource>,
    /// When its sync ended.
    pub deployed_at: UnixMillis,
    /// How long its sync took, when Argo CD wrote when it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<i64>,
    /// Who asked for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Argo CD started it by itself.
    #[serde(default)]
    pub automated: bool,
    /// It is the last one: what the Application deployed is in place since.
    #[serde(default)]
    pub current: bool,
}

/// One source of a version.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VersionSource {
    /// Its repository, without the user name or the password an URL can carry.
    pub repository: String,
    /// Its path in the repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its Helm chart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<String>,
    /// What the Application asked for (a branch, a tag, a chart version).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// What was deployed: the whole commit, or the chart version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The tool whose settings this source carries (`Helm`, `Kustomize`), which come back
    /// with it. The settings themselves are never here: they can hold a password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<String>,
}

/// What the popup of "Revenir à cette version…" of an Application says, read from it when
/// the popup opens.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApplicationRollback {
    /// The version in place.
    pub from: DeployedVersion,
    /// The one that comes back.
    pub to: DeployedVersion,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(sync: Option<&str>, health: Option<&str>) -> DeployedResource {
        DeployedResource {
            sync: sync.map(str::to_string),
            health: health.map(str::to_string),
            ..DeployedResource::default()
        }
    }

    #[test]
    fn a_health_that_is_not_known_is_never_healthy() {
        for (sync, health, severity) in [
            (Some("Synced"), None, Severity::Unknown),
            (None, None, Severity::Unknown),
            (Some("Synced"), Some("Healthy"), Severity::Healthy),
            (Some("Synced"), Some("Unknown"), Severity::Warning),
            (Some("Synced"), Some("Suspended"), Severity::Warning),
            (Some("Synced"), Some("Progressing"), Severity::Progressing),
            (Some("OutOfSync"), None, Severity::Warning),
            (Some("OutOfSync"), Some("Progressing"), Severity::Warning),
            (Some("OutOfSync"), Some("Missing"), Severity::Failing),
            (Some("Synced"), Some("Degraded"), Severity::Failing),
        ] {
            assert_eq!(
                resource(sync, health).severity(),
                severity,
                "{sync:?} {health:?}"
            );
        }
    }

    #[test]
    fn the_counts_say_what_is_not_kept_too() {
        let depth = ApplicationDepth {
            resources: vec![resource(None, None)],
            more_resources: 4,
            versions: vec![DeployedVersion {
                id: 7,
                ..DeployedVersion::default()
            }],
            more_versions: 2,
            ..ApplicationDepth::default()
        };
        assert_eq!((depth.resource_count(), depth.version_count()), (5, 3));
        assert!(depth.version(7).is_some() && depth.version(6).is_none());
    }
}
