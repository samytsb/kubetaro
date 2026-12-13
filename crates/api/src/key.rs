//! Object kinds and object keys.

use serde::{Deserialize, Serialize};

use crate::resources::ResourceId;

/// The kinds of objects the core knows about in v0.
///
/// The string form (serde and [`Kind::as_str`]) is the Kubernetes `kind` name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    /// core/v1 Pod.
    Pod,
    /// external-secrets.io ExternalSecret.
    ExternalSecret,
    /// external-secrets.io SecretStore (namespaced).
    SecretStore,
    /// external-secrets.io ClusterSecretStore (cluster-scoped).
    ClusterSecretStore,
    /// core/v1 Secret: listed and watched as metadata; its values are read only on
    /// request ("Show values", the YAML tab).
    Secret,
    /// core/v1 ConfigMap, metadata only.
    ConfigMap,
    /// core/v1 Event.
    Event,
    /// The direct owner of a Pod (its ownerReference, for example a ReplicaSet).
    ///
    /// Owners are not watched in v0.1: only their name is known. The real Kubernetes kind
    /// of the owner travels next to the key (for example
    /// [`crate::chain::ChainNode::owner_kind`]).
    Owner,
    /// Any other kind the cluster serves, shown by the generic browser:
    /// its group, version and plural are in the discovered
    /// [`crate::resources::KindList`]. Never watched by the engine, never stored.
    Resource(ResourceId),
}

impl Kind {
    /// Every kind of the engine, in declaration order ([`Kind::Resource`] is not one:
    /// it stands for any discovered kind).
    pub const ALL: [Kind; 8] = [
        Kind::Pod,
        Kind::ExternalSecret,
        Kind::SecretStore,
        Kind::ClusterSecretStore,
        Kind::Secret,
        Kind::ConfigMap,
        Kind::Event,
        Kind::Owner,
    ];

    /// The stable string form of the kind (same as its serde form).
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Pod => "Pod",
            Kind::ExternalSecret => "ExternalSecret",
            Kind::SecretStore => "SecretStore",
            Kind::ClusterSecretStore => "ClusterSecretStore",
            Kind::Secret => "Secret",
            Kind::ConfigMap => "ConfigMap",
            Kind::Event => "Event",
            Kind::Owner => "Owner",
            Kind::Resource(_) => "Resource",
        }
    }

    /// Whether objects of this kind live in a namespace. For [`Kind::Resource`] the
    /// answer is in its [`crate::resources::ResourceKind`]; this says `true`.
    pub fn is_namespaced(self) -> bool {
        !matches!(self, Kind::ClusterSecretStore)
    }
}

/// The identity of one object inside the active context: kind, namespace and name.
///
/// `namespace` is `None` for cluster-scoped objects (ClusterSecretStore).
/// Keys sort by kind, then namespace, then name, which gives a deterministic order to
/// every map and every JSON output built from them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ObjectKey {
    /// Kind of the object.
    pub kind: Kind,
    /// Namespace, or `None` for a cluster-scoped object.
    pub namespace: Option<String>,
    /// Name of the object.
    pub name: String,
}

impl ObjectKey {
    /// Builds the key of a namespaced object.
    pub fn namespaced(kind: Kind, namespace: &str, name: &str) -> Self {
        ObjectKey {
            kind,
            namespace: Some(namespace.to_string()),
            name: name.to_string(),
        }
    }

    /// Builds the key of a cluster-scoped object.
    pub fn cluster(kind: Kind, name: &str) -> Self {
        ObjectKey {
            kind,
            namespace: None,
            name: name.to_string(),
        }
    }
}

/// The scope of one data source: a kind, either cluster-wide (`namespace: None`) or for
/// one namespace (per-namespace watches).
///
/// Freshness and undecoded counters are tracked per scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Scope {
    /// Kind watched by the source.
    pub kind: Kind,
    /// Namespace of a per-namespace source, `None` for a cluster-wide source.
    pub namespace: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_serde_form_matches_as_str() {
        for kind in Kind::ALL {
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{}\"", kind.as_str()));
        }
    }

    #[test]
    fn keys_sort_by_kind_then_namespace_then_name() {
        let a = ObjectKey::namespaced(Kind::Pod, "a", "z");
        let b = ObjectKey::namespaced(Kind::Pod, "b", "a");
        let c = ObjectKey::namespaced(Kind::Secret, "a", "a");
        assert!(a < b);
        assert!(b < c);
    }
}
