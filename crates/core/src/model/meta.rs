//! Compact object metadata, shared by every kind.

use std::collections::BTreeMap;

use kd_api::{Kind, ObjectKey, UnixMillis};
use serde::{Deserialize, Serialize};

use super::interner::Sym;
use super::uid::Uid;

/// The annotation of the mirror of a static Pod, which the kubelet starts from a file of its
/// Node: the hash of that file. The kubelet names the Pod by it in its Events.
pub const MIRROR_POD: &str = "kubernetes.io/config.mirror";

/// Annotations whose values may be kept. Every other annotation value is skipped at
/// deserialization without being allocated, in particular
/// `kubectl.kubernetes.io/last-applied-configuration`.
pub const ANNOTATION_ALLOWLIST: &[&str] = &[
    "kubernetes.io/description",
    // The Events of a static Pod are read by it.
    MIRROR_POD,
    // The files of a Pod start in the container it names.
    kd_api::detail::DEFAULT_CONTAINER,
    "kubernetes.io/service-account.name",
    // `"true"` on the default StorageClass (the "Stockage" group reads it).
    "storageclass.kubernetes.io/is-default-class",
    "storageclass.beta.kubernetes.io/is-default-class",
    // `<application>:<group>/<kind>:<namespace>/<name>` on an object Argo CD applied:
    // the popup of a scale says that a sync may revert it.
    "argocd.argoproj.io/tracking-id",
    // Two numbers that Argo Rollouts writes on a Rollout: its version, and the generation of
    // the Deployment it points to (its page reads them).
    "rollout.argoproj.io/revision",
    "rollout.argoproj.io/workload-generation",
];

/// Whether the value of this annotation may be kept.
pub fn is_allowed_annotation(key: &str) -> bool {
    ANNOTATION_ALLOWLIST.contains(&key)
}

/// Labels or allowlisted annotations: a small sorted list of key and value pairs.
///
/// The serde form is a map (`{app: web}`), the memory form a `Vec`, which is smaller.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "BTreeMap<Sym, Sym>", into = "BTreeMap<Sym, Sym>")]
pub struct Pairs(pub Vec<(Sym, Sym)>);

impl Pairs {
    /// The value of a key.
    pub fn get(&self, key: &str) -> Option<&Sym> {
        self.0
            .iter()
            .find(|(candidate, _)| candidate.as_str() == key)
            .map(|(_, value)| value)
    }

    /// Whether there is no pair.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<BTreeMap<Sym, Sym>> for Pairs {
    fn from(map: BTreeMap<Sym, Sym>) -> Self {
        Pairs(map.into_iter().collect())
    }
}

impl From<Pairs> for BTreeMap<Sym, Sym> {
    fn from(pairs: Pairs) -> Self {
        pairs.0.into_iter().collect()
    }
}

/// One `metadata.ownerReferences` entry.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OwnerRef {
    /// Kubernetes kind of the owner (`ReplicaSet`, `ExternalSecret`).
    pub kind: Sym,
    /// Name of the owner.
    pub name: Sym,
    /// UID of the owner.
    pub uid: Uid,
    /// `controller: true`.
    pub controller: bool,
}

/// Compact `metadata` kept for every object.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Meta {
    /// `metadata.name`.
    pub name: Sym,
    /// `metadata.namespace`, `None` for cluster-scoped objects.
    pub namespace: Option<Sym>,
    /// `metadata.uid`.
    pub uid: Uid,
    /// `metadata.labels`.
    pub labels: Pairs,
    /// Allowlisted annotations only ([`ANNOTATION_ALLOWLIST`]).
    pub annotations: Pairs,
    /// `metadata.ownerReferences`.
    pub owner_references: Vec<OwnerRef>,
    /// `metadata.creationTimestamp`.
    pub created_at: UnixMillis,
    /// `metadata.deletionTimestamp`.
    pub deleted_at: Option<UnixMillis>,
}

impl Meta {
    /// The key of this object for `kind`.
    pub fn key(&self, kind: Kind) -> ObjectKey {
        ObjectKey {
            kind,
            namespace: self
                .namespace
                .as_ref()
                .map(|namespace| namespace.to_string()),
            name: self.name.to_string(),
        }
    }

    /// The controller owner reference, or the first owner reference.
    pub fn direct_owner(&self) -> Option<&OwnerRef> {
        self.owner_references
            .iter()
            .find(|owner| owner.controller)
            .or_else(|| self.owner_references.first())
    }
}

/// Names of the keys of a Secret or a ConfigMap, read from `managedFields`
/// (`f:data`, `f:stringData`, `f:binaryData`, all managers).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyNames {
    /// The key names, sorted and without duplicates.
    Known(Vec<Sym>),
    /// `managedFields` gives no key name: the UI shows "unknown keys". A key absence is
    /// never asserted on `managedFields` alone.
    #[default]
    Unknown,
}

impl KeyNames {
    /// Whether the key is known to exist. `None` when the keys are unknown.
    pub fn contains(&self, key: &str) -> Option<bool> {
        match self {
            KeyNames::Known(keys) => Some(keys.iter().any(|known| known.as_str() == key)),
            KeyNames::Unknown => None,
        }
    }
}
