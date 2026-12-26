//! Which API resource a watch, a list or a GET reads, and its URL paths.

use kd_api::Kind;
use thiserror::Error;

/// One API resource as the core reads it.
///
/// The `watch` module turns it into `kube::core::Request::new(spec.collection_path(ns)?)`.
/// With `metadata_only`, every list and watch sends the single
/// media type [`crate::decode_meta::METADATA_MEDIA_TYPE`] (note: `kube-core`'s
/// `watch_metadata` sets `as=PartialObjectMetadata`; the watch module overrides
/// `Accept` with the list form) and the body is checked with
/// [`crate::decode_meta::check_metadata_response`] before any decoding.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResourceSpec {
    /// The engine kind of the objects.
    pub kind: Kind,
    /// API group, empty for the core group (`""`, `external-secrets.io`).
    pub group: String,
    /// API version (`v1`, `v1beta1`). For ESO, the version chosen from the CRD.
    pub version: String,
    /// Plural resource name in URLs (`pods`, `externalsecrets`).
    pub plural: String,
    /// Whether the resource is namespaced.
    pub namespaced: bool,
    /// Read in `PartialObjectMetadata` form only (Secrets and ConfigMaps).
    pub metadata_only: bool,
}

/// A namespace or a name that cannot go in a URL path.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ResourcePathError {
    /// Not a name the request can carry.
    #[error("invalid name or namespace in a request path")]
    InvalidName,
    /// A namespace was given for a cluster-scoped resource.
    #[error("namespace given for a cluster-scoped resource")]
    NamespaceOnClusterResource,
}

impl ResourceSpec {
    /// core/v1 Pods.
    pub fn pods() -> Self {
        ResourceSpec::core(Kind::Pod, "pods", false)
    }

    /// core/v1 Secrets, metadata only (never a full Secret).
    pub fn secrets_metadata() -> Self {
        ResourceSpec::core(Kind::Secret, "secrets", true)
    }

    /// core/v1 ConfigMaps, metadata only.
    pub fn config_maps_metadata() -> Self {
        ResourceSpec::core(Kind::ConfigMap, "configmaps", true)
    }

    /// core/v1 Events (filtered by field selectors in the watch configuration).
    pub fn events() -> Self {
        ResourceSpec::core(Kind::Event, "events", false)
    }

    /// external-secrets.io ExternalSecrets at `version` (for example `v1`).
    pub fn external_secrets(version: &str) -> Self {
        ResourceSpec::eso(Kind::ExternalSecret, version, "externalsecrets", true)
    }

    /// external-secrets.io SecretStores at `version`.
    pub fn secret_stores(version: &str) -> Self {
        ResourceSpec::eso(Kind::SecretStore, version, "secretstores", true)
    }

    /// external-secrets.io ClusterSecretStores at `version` (cluster-scoped).
    pub fn cluster_secret_stores(version: &str) -> Self {
        ResourceSpec::eso(
            Kind::ClusterSecretStore,
            version,
            "clustersecretstores",
            false,
        )
    }

    fn core(kind: Kind, plural: &str, metadata_only: bool) -> Self {
        ResourceSpec {
            kind,
            group: String::new(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
            metadata_only,
        }
    }

    fn eso(kind: Kind, version: &str, plural: &str, namespaced: bool) -> Self {
        ResourceSpec {
            kind,
            group: "external-secrets.io".to_string(),
            version: version.to_string(),
            plural: plural.to_string(),
            namespaced,
            metadata_only: false,
        }
    }

    /// `apiVersion` of the objects: `v1` or `external-secrets.io/v1`.
    pub fn api_version(&self) -> String {
        if self.group.is_empty() {
            self.version.clone()
        } else {
            format!("{}/{}", self.group, self.version)
        }
    }

    /// The collection path: `/api/v1/pods`, `/api/v1/namespaces/{ns}/pods`,
    /// `/apis/{group}/{version}/namespaces/{ns}/{plural}`. `namespace` is `None` for a
    /// cluster-wide list or watch.
    pub fn collection_path(&self, namespace: Option<&str>) -> Result<String, ResourcePathError> {
        let root = if self.group.is_empty() {
            format!("/api/{}", self.version)
        } else {
            format!("/apis/{}/{}", self.group, self.version)
        };
        match namespace {
            None => Ok(format!("{root}/{}", self.plural)),
            Some(_) if !self.namespaced => Err(ResourcePathError::NamespaceOnClusterResource),
            Some(namespace) => {
                check_name(namespace)?;
                Ok(format!("{root}/namespaces/{namespace}/{}", self.plural))
            }
        }
    }

    /// The path of one object to change, or whose values or logs are read: its name has DNS
    /// subdomain characters only. [`Self::read_path`] takes the other names too.
    pub fn object_path(
        &self,
        namespace: Option<&str>,
        name: &str,
    ) -> Result<String, ResourcePathError> {
        check_name(name)?;
        self.read_path(namespace, name)
    }

    /// The path of one object to read: any name that is one segment of a path as it is
    /// written. The names of RBAC hold `:` and capitals (`system:node`).
    pub fn read_path(
        &self,
        namespace: Option<&str>,
        name: &str,
    ) -> Result<String, ResourcePathError> {
        check_segment(name)?;
        Ok(format!("{}/{name}", self.collection_path(namespace)?))
    }
}

/// One segment of a path that needs no escape: 1 to 253 visible ASCII characters, none of
/// which ends the segment (for some proxies, `\` is a `/`) or starts an escape, and not a
/// relative segment.
fn check_segment(name: &str) -> Result<(), ResourcePathError> {
    let valid_length = !name.is_empty() && name.len() <= 253;
    let valid_characters = name
        .bytes()
        .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'/' | b'\\' | b'%' | b'?' | b'#'));
    if valid_length && valid_characters && name != "." && name != ".." {
        Ok(())
    } else {
        Err(ResourcePathError::InvalidName)
    }
}

/// A namespace, or the name most objects have (a DNS subdomain): lower-case letters, digits,
/// `-` and `.`, 1 to 253 bytes.
fn check_name(name: &str) -> Result<(), ResourcePathError> {
    let valid_length = !name.is_empty() && name.len() <= 253;
    let valid_characters = name.bytes().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
    });
    if valid_length && valid_characters && name != "." && name != ".." {
        Ok(())
    } else {
        Err(ResourcePathError::InvalidName)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_follow_api_conventions() {
        assert_eq!(
            ResourceSpec::pods().collection_path(None).unwrap(),
            "/api/v1/pods"
        );
        assert_eq!(
            ResourceSpec::secrets_metadata()
                .object_path(Some("payments"), "db-creds")
                .unwrap(),
            "/api/v1/namespaces/payments/secrets/db-creds"
        );
        assert_eq!(
            ResourceSpec::external_secrets("v1")
                .collection_path(Some("payments"))
                .unwrap(),
            "/apis/external-secrets.io/v1/namespaces/payments/externalsecrets"
        );
        assert_eq!(
            ResourceSpec::cluster_secret_stores("v1").collection_path(Some("ns")),
            Err(ResourcePathError::NamespaceOnClusterResource)
        );
        assert_eq!(
            ResourceSpec::pods().object_path(Some("ns"), "../secrets"),
            Err(ResourcePathError::InvalidName)
        );
        let node = ResourceSpec::cluster_secret_stores("v1");
        assert_eq!(
            node.read_path(None, "system:Node").unwrap(),
            "/apis/external-secrets.io/v1/clustersecretstores/system:Node"
        );
        assert_eq!(
            node.object_path(None, "system:Node"),
            Err(ResourcePathError::InvalidName),
            "not in a request that changes it"
        );
        assert_eq!(
            ResourceSpec::external_secrets("v1").api_version(),
            "external-secrets.io/v1"
        );
    }
}
