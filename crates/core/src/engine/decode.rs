//! Decoding the raw object of a delta with the decoder of its kind.
//!
//! The raw JSON is a transient input: it is decoded at once into a compact model type
//! (whose types cannot hold a Secret value) and never kept.

use kd_api::{Code, Kind, ObjectKey};

use crate::decode_eso::{decode_external_secret, decode_secret_store};
use crate::decode_meta::{decode_config_map_meta, decode_event, decode_secret_meta};
use crate::decode_pod::decode_pod;
use crate::model::wire::peek_identity;
use crate::model::{
    ConfigMapMeta, DecodeError, EventCompact, ExternalSecret, Interner, Meta, Pod, SecretMeta,
    SecretStore,
};

/// One decoded object, of any watched kind.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Decoded {
    /// A Pod.
    Pod(Pod),
    /// An ExternalSecret.
    ExternalSecret(ExternalSecret),
    /// A SecretStore or a ClusterSecretStore.
    SecretStore(SecretStore),
    /// A Secret, metadata only.
    Secret(SecretMeta),
    /// A ConfigMap, metadata only.
    ConfigMap(ConfigMapMeta),
    /// An Event.
    Event(EventCompact),
}

impl Decoded {
    /// The key of the object.
    pub(crate) fn key(&self) -> ObjectKey {
        match self {
            Decoded::Pod(pod) => pod.meta.key(Kind::Pod),
            Decoded::ExternalSecret(external_secret) => {
                external_secret.meta.key(Kind::ExternalSecret)
            }
            Decoded::SecretStore(store) => store.meta.key(store.kind()),
            Decoded::Secret(secret) => secret.meta.key(Kind::Secret),
            Decoded::ConfigMap(config_map) => config_map.meta.key(Kind::ConfigMap),
            Decoded::Event(event) => event.meta.key(Kind::Event),
        }
    }
}

/// Decodes the raw object of a delta of the watch of `kind`.
///
/// A SecretStore watch only accepts SecretStores, and a ClusterSecretStore watch only
/// ClusterSecretStores: another kind gives `decode.unexpected_kind` at `kind`.
/// [`Kind::Owner`] is never watched.
pub(crate) fn decode_object(
    kind: Kind,
    json: &str,
    interner: &mut Interner,
) -> Result<Decoded, DecodeError> {
    match kind {
        Kind::Pod => decode_pod(json, interner).map(Decoded::Pod),
        Kind::ExternalSecret => decode_external_secret(json, interner).map(Decoded::ExternalSecret),
        Kind::SecretStore | Kind::ClusterSecretStore => {
            let store = decode_secret_store(json, interner)?;
            if store.kind() == kind {
                Ok(Decoded::SecretStore(store))
            } else {
                Err(DecodeError::new(Code::DecodeUnexpectedKind, "kind"))
            }
        }
        Kind::Secret => decode_secret_meta(json, interner).map(Decoded::Secret),
        Kind::ConfigMap => decode_config_map_meta(json, interner).map(Decoded::ConfigMap),
        Kind::Event => decode_event(json, interner).map(Decoded::Event),
        Kind::Owner | Kind::Resource(_) => {
            Err(DecodeError::new(Code::DecodeUnexpectedKind, "kind"))
        }
    }
}

/// The key of an object read from its identity only (`metadata.name` and
/// `metadata.namespace`), for a deletion whose object does not decode.
///
/// `None` when the JSON has no name. A cluster-scoped kind never gets a namespace.
pub(crate) fn identity_key(kind: Kind, json: &str) -> Option<ObjectKey> {
    let identity = peek_identity(json)?;
    let name = identity.metadata.name?;
    let namespace = if kind.is_namespaced() {
        identity.metadata.namespace
    } else {
        None
    };
    Some(ObjectKey {
        kind,
        namespace,
        name,
    })
}

/// An Event that stands for a deleted Event whose object does not decode: only its key
/// is known, and its nil uid matches any kept Event of the same key.
pub(crate) fn event_with_key(key: &ObjectKey, interner: &mut Interner) -> EventCompact {
    EventCompact {
        meta: Meta {
            name: interner.intern(&key.name),
            namespace: interner.intern_opt(key.namespace.as_deref()),
            ..Meta::default()
        },
        ..EventCompact::default()
    }
}

/// Whether a decode error of a Secret or ConfigMap object means the API server did not
/// answer in the metadata-only form: the watch must then stop for
/// good, and the core never asks for the full object.
pub(crate) fn is_metadata_refusal(kind: Kind, error: &DecodeError) -> bool {
    let metadata_kind = matches!(kind, Kind::Secret | Kind::ConfigMap);
    let wrong_form = matches!(
        error.code,
        Code::DecodeUnexpectedKind
            | Code::DecodeUnsupportedVersion
            | Code::WatchMetadataUnsupported
    );
    metadata_kind && wrong_form
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_key_of_a_cluster_kind_has_no_namespace() {
        let key = identity_key(
            Kind::ClusterSecretStore,
            r#"{"metadata":{"name":"aws","namespace":"ignored"}}"#,
        );
        assert_eq!(
            key,
            Some(ObjectKey::cluster(Kind::ClusterSecretStore, "aws"))
        );
        assert_eq!(identity_key(Kind::Pod, r#"{"metadata":{}}"#), None);
    }

    #[test]
    fn a_cluster_store_on_the_namespaced_store_watch_is_refused() {
        let mut interner = Interner::new();
        let json = r#"{"apiVersion":"external-secrets.io/v1","kind":"ClusterSecretStore",
            "metadata":{"name":"aws"},"spec":{"provider":{"aws":{}}}}"#;
        let error = decode_object(Kind::SecretStore, json, &mut interner).unwrap_err();
        assert_eq!(error, DecodeError::new(Code::DecodeUnexpectedKind, "kind"));
        assert!(decode_object(Kind::ClusterSecretStore, json, &mut interner).is_ok());
    }

    #[test]
    fn a_full_secret_is_a_metadata_refusal() {
        let mut interner = Interner::new();
        let json = r#"{"apiVersion":"v1","kind":"Secret","metadata":{"name":"db"},
            "data":{"password":"a2Qtd2l0bmVzcw=="}}"#;
        let error = decode_object(Kind::Secret, json, &mut interner).unwrap_err();
        assert!(is_metadata_refusal(Kind::Secret, &error));
        assert!(!is_metadata_refusal(Kind::Pod, &error));
    }
}
