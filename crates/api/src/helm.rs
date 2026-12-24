//! Helm releases: what the core reads and a UI shows. Read only.
//!
//! Helm 3 and 4 keep one Secret per revision of a release (type `helm.sh/release.v1`,
//! named `sh.helm.release.v1.<release>.v<revision>`). Its labels say the release, the
//! revision and the status; its content holds the chart, the values, the notes and the
//! manifest, compressed.
//!
//! # What is read, and when
//!
//! - The list and the history come from the labels alone (the metadata form of the
//!   Secrets): [`releases`] is a kind of the generic browser ([`crate::resources`]) whose
//!   rows the core builds, one per release; [`ReleaseSummary`] is its history.
//! - The content is read on a click only: [`crate::Command::ReadRelease`] sends ONE `GET`
//!   of the ONE Secret of that revision. The host checks that the release is the one open
//!   in the detail and that its history holds the revision (else
//!   `protected.invalid_target`), then answers [`crate::Event::ReleaseShown`] or
//!   [`crate::Event::ReleaseFailed`]. The content goes with
//!   [`crate::Event::ReleaseHidden`]: on [`crate::Command::HideRelease`], when the detail
//!   moves, when the release changes, and when the connection ends.
//!
//! # Values are secret
//!
//! The values of a release often hold passwords: they follow the rules of the values of a
//! Secret ([`crate::secret_values`]). Every free text of a [`ReleaseContent`] is a
//! [`RevealedValue`], wiped when the last clone goes and absent from the `Debug` and JSON
//! forms. A content never reaches an engine state, the store, a log, the diagnostic
//! report or the assistant.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::key::{Kind, ObjectKey};
use crate::resources::{KindList, ResourceId};
use crate::secret_values::RevealedValue;
use crate::time::UnixMillis;

/// The group of the kind of the releases. No API server serves it: the core reads the
/// Secrets of Helm instead.
pub const GROUP: &str = "helm.sh";

/// The version of the storage format (`helm.sh/release.v1`).
pub const VERSION: &str = "v1";

/// The plural name of the releases.
pub const RELEASES: &str = "releases";

/// The name of the kind (with a space: never the name of a kind of the cluster).
pub const KIND_NAME: &str = "Helm release";

/// Most revisions a history shows (Helm keeps 10 by default).
pub const MAX_REVISIONS: usize = 100;

/// Most objects of a manifest shown.
pub const MAX_OBJECTS: usize = 1_000;

/// The columns of the list, in the words of `helm list`.
pub mod columns {
    /// The name of the release.
    pub const NAME: &str = "Name";
    /// The status of its latest revision.
    pub const STATUS: &str = "Status";
    /// The number of its latest revision.
    pub const REVISION: &str = "Revision";
    /// When its latest revision was written.
    pub const UPDATED: &str = "Updated";
}

/// The identity of the kind of the releases.
pub fn releases() -> ResourceId {
    ResourceId::of(GROUP, RELEASES)
}

/// Whether `kind` is the kind of the releases.
pub fn is_release(kind: Kind) -> bool {
    kind == Kind::Resource(releases())
}

/// The key of a release.
pub fn release_key(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(releases()), namespace, name)
}

/// One revision of a release, from the labels of its Secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRevision {
    /// Its number, from 1.
    pub revision: u32,
    /// Its status in the word of Helm (`deployed`, `superseded`, `failed`…), sanitized,
    /// never translated.
    pub status: String,
    /// When its Secret was created.
    pub updated_at: Option<UnixMillis>,
}

/// The history of a release, from the labels of its Secrets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseSummary {
    /// The revisions Helm kept, newest first, at most [`MAX_REVISIONS`].
    pub history: Vec<ReleaseRevision>,
    /// How many older revisions are not listed here.
    pub more: u32,
}

impl ReleaseSummary {
    /// The latest revision.
    pub fn latest(&self) -> Option<&ReleaseRevision> {
        self.history.first()
    }

    /// Whether the history holds `revision`.
    pub fn holds(&self, revision: u32) -> bool {
        self.history.iter().any(|held| held.revision == revision)
    }
}

/// The chart of a revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseChart {
    /// Its name, sanitized.
    pub name: String,
    /// Its version, sanitized.
    pub version: String,
    /// The version of the application it installs, sanitized.
    pub app_version: Option<String>,
}

/// One object of the manifest of a revision: its identity only. The manifest itself is
/// never shown (it may hold the data of a Secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseObject {
    /// `apiVersion` (`apps/v1`), sanitized.
    pub api_version: String,
    /// The Kubernetes kind (`Deployment`), sanitized.
    pub kind: String,
    /// The namespace the manifest writes, if any.
    pub namespace: Option<String>,
    /// The name.
    pub name: String,
}

impl ReleaseObject {
    /// The API group of the object.
    fn group(&self) -> &str {
        self.api_version
            .split_once('/')
            .map_or("", |(group, _)| group)
    }

    /// The key that opens this object, when the cluster serves its kind with `list`. An
    /// object of a namespaced kind without a namespace is in the one of the release, as
    /// Helm creates it.
    pub fn key(&self, kinds: &KindList, release_namespace: &str) -> Option<ObjectKey> {
        let kind = kinds
            .kinds
            .iter()
            .find(|known| known.name == self.kind && known.group == self.group())?;
        if self.name.is_empty() {
            return None;
        }
        Some(if kind.namespaced {
            let namespace = self.namespace.as_deref().unwrap_or(release_namespace);
            ObjectKey::namespaced(kind.kind, namespace, &self.name)
        } else {
            ObjectKey::cluster(kind.kind, &self.name)
        })
    }
}

/// What the Secret of one revision holds, read on request. `Debug` prints counts only.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ReleaseContent {
    /// The chart.
    pub chart: Option<ReleaseChart>,
    /// What Helm says of the revision (`Upgrade complete`, or why it failed).
    pub description: Option<RevealedValue>,
    /// The notes of the chart (`NOTES.txt`), if any.
    pub notes: Option<RevealedValue>,
    /// The values the user set, in YAML (`helm get values`); `None` when none is set.
    pub user_values: Option<RevealedValue>,
    /// All the values, those of the chart included, in YAML (`helm get values --all`);
    /// `None` when there is none.
    pub all_values: Option<RevealedValue>,
    /// The objects of the manifest, in its order, at most [`MAX_OBJECTS`].
    pub objects: Vec<ReleaseObject>,
    /// How many more objects the manifest holds.
    pub more_objects: u32,
}

impl fmt::Debug for ReleaseContent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReleaseContent")
            .field("objects", &self.objects.len())
            .field("content", &"[hidden]")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;
    use crate::resources::{KindCategory, ResourceKind};
    use crate::secret_values::RevealedEncoding;

    const WITNESS: &str = "kd-witness-helm-api";

    fn text(value: &str) -> Option<RevealedValue> {
        Some(RevealedValue::new(
            RevealedEncoding::Text,
            SecretString::from(value),
        ))
    }

    #[test]
    fn a_content_never_reaches_debug_or_json() {
        let content = ReleaseContent {
            chart: Some(ReleaseChart {
                name: "shop".to_string(),
                version: "1.2.3".to_string(),
                app_version: None,
            }),
            description: text(WITNESS),
            notes: text(WITNESS),
            user_values: text(WITNESS),
            all_values: text(WITNESS),
            objects: Vec::new(),
            more_objects: 0,
        };
        assert!(!format!("{content:?}").contains(WITNESS));
        let json = serde_json::to_string(&content).expect("JSON");
        assert!(!json.contains(WITNESS), "{json}");
        let back: ReleaseContent = serde_json::from_str(&json).expect("a content");
        assert!(back.user_values.is_some_and(|values| values.is_empty()));
    }

    #[test]
    fn an_object_opens_when_its_kind_is_served() {
        let kind = |group: &str, plural: &str, name: &str, namespaced: bool| ResourceKind {
            id: ResourceId::of(group, plural),
            kind: Kind::Resource(ResourceId::of(group, plural)),
            name: name.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced,
            can_list: true,
            can_watch: true,
            category: KindCategory::Workloads,
            dedicated_page: false,
        };
        let kinds = KindList {
            kinds: vec![
                kind("apps", "deployments", "Deployment", true),
                kind(
                    "rbac.authorization.k8s.io",
                    "clusterroles",
                    "ClusterRole",
                    false,
                ),
            ],
            ..KindList::default()
        };
        let object = |api_version: &str, kind: &str, namespace: Option<&str>| ReleaseObject {
            api_version: api_version.to_string(),
            kind: kind.to_string(),
            namespace: namespace.map(str::to_string),
            name: "web".to_string(),
        };
        let deployments = Kind::Resource(ResourceId::of("apps", "deployments"));
        assert_eq!(
            object("apps/v1", "Deployment", None).key(&kinds, "shop"),
            Some(ObjectKey::namespaced(deployments, "shop", "web"))
        );
        assert_eq!(
            object("apps/v1", "Deployment", Some("other")).key(&kinds, "shop"),
            Some(ObjectKey::namespaced(deployments, "other", "web"))
        );
        // A cluster-scoped kind ignores a namespace the manifest writes.
        let role = object("rbac.authorization.k8s.io/v1", "ClusterRole", Some("shop"));
        assert_eq!(
            role.key(&kinds, "shop").map(|key| key.namespace),
            Some(None)
        );
        // Another group, or a kind the cluster does not serve: no link.
        assert_eq!(object("v1", "Deployment", None).key(&kinds, "shop"), None);
        assert_eq!(object("v1", "Widget", None).key(&kinds, "shop"), None);
    }
}
