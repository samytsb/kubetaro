//! The SecretStore and ClusterSecretStore decoder.
//!
//! Kept: the provider name (the single key under `spec.provider`) and
//! `status.conditions`. The provider configuration is read by [`ProviderName`], a
//! visitor that keeps the key and skips its value with [`IgnoredAny`], so that no
//! provider value (for example `spec.provider.fake.data[].value`) is ever allocated.
//! Every other field of the spec is skipped by serde.

use std::fmt;

use kd_api::{Code, Kind};
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::api_version::object_version;
use super::condition::{WireCondition, convert_conditions};
use super::shared::{ItemDefaults, null_as_default, require_namespace, undecoded_record};
use crate::model::wire::{WireMeta, from_json, peek_identity, split_list};
use crate::model::{DecodeError, DecodedList, Interner, SecretStore, StoreScope};

/// A SecretStore or ClusterSecretStore as the API server sends it, reduced to the kept
/// fields.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireSecretStore {
    kind: Option<String>,
    api_version: Option<String>,
    metadata: WireMeta,
    #[serde(deserialize_with = "null_as_default")]
    spec: WireStoreSpec,
    #[serde(deserialize_with = "null_as_default")]
    status: WireStoreStatus,
}

/// `spec`: only the provider name.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireStoreSpec {
    provider: Option<ProviderName>,
}

/// `status`: only the conditions.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireStoreStatus {
    #[serde(deserialize_with = "null_as_default")]
    conditions: Vec<WireCondition>,
}

/// The name of the provider: the single key under `spec.provider` (`aws`, `vault`,
/// `kubernetes`, `fake`). The value of the key, the provider configuration, is skipped
/// with [`IgnoredAny`] and never allocated. `None` for an empty map.
#[derive(Debug, Default)]
struct ProviderName(Option<String>);

impl<'de> Deserialize<'de> for ProviderName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ProviderNameVisitor)
    }
}

/// The serde visitor behind [`ProviderName`].
struct ProviderNameVisitor;

impl<'de> Visitor<'de> for ProviderNameVisitor {
    type Value = ProviderName;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a map with one provider")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Some(name) = map.next_key::<String>()? else {
            return Ok(ProviderName(None));
        };
        map.next_value::<IgnoredAny>()?;
        // ESO allows one provider only; any further entry is skipped too.
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(ProviderName(Some(name)))
    }
}

/// Decodes one store; its `kind` (or the list kind in `defaults`) sets the scope.
pub(super) fn decode(
    json: &str,
    defaults: ItemDefaults<'_>,
    interner: &mut Interner,
) -> Result<SecretStore, DecodeError> {
    let wire: WireSecretStore = from_json(json)?;
    let scope = store_scope(wire.kind.as_deref().or(defaults.kind))?;
    let version = object_version(wire.api_version.as_deref().or(defaults.api_version))?;
    let mut meta = wire.metadata.into_meta(interner)?;
    match scope {
        StoreScope::Namespaced => require_namespace(&meta)?,
        // Cluster-scoped: a namespace sent by mistake is dropped so that the key stays
        // cluster-wide.
        StoreScope::Cluster => meta.namespace = None,
    }
    let provider_name = wire.spec.provider.and_then(|provider| provider.0);
    Ok(SecretStore {
        meta,
        version,
        scope,
        provider: interner.intern_opt(provider_name.as_deref()),
        conditions: convert_conditions(wire.status.conditions, "status.conditions", interner)?,
    })
}

/// Decodes a `SecretStoreList` or a `ClusterSecretStoreList`; items that fail become
/// [`crate::model::Undecoded`] records instead of failing the list.
pub(super) fn decode_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<SecretStore>, DecodeError> {
    let list = split_list(json)?;
    let item_kind = match list.kind.as_deref() {
        None => None,
        Some("SecretStoreList") => Some("SecretStore"),
        Some("ClusterSecretStoreList") => Some("ClusterSecretStore"),
        Some(_) => return Err(DecodeError::new(Code::DecodeUnexpectedKind, "kind")),
    };
    let defaults = ItemDefaults {
        kind: item_kind,
        api_version: list.api_version.as_deref(),
    };
    let mut decoded = DecodedList {
        items: Vec::with_capacity(list.items.len()),
        undecoded: Vec::new(),
        resource_version: list.metadata.resource_version.clone(),
    };
    for item in &list.items {
        let item_json = item.get();
        match decode(item_json, defaults, interner) {
            Ok(store) => decoded.items.push(store),
            Err(error) => {
                let kind = record_kind(item_json, defaults);
                let record = undecoded_record(kind, item_json, &error, defaults, interner);
                decoded.undecoded.push(record);
            }
        }
    }
    Ok(decoded)
}

/// The scope given by a store `kind`.
fn store_scope(kind: Option<&str>) -> Result<StoreScope, DecodeError> {
    match kind {
        Some("SecretStore") => Ok(StoreScope::Namespaced),
        Some("ClusterSecretStore") => Ok(StoreScope::Cluster),
        Some(_) => Err(DecodeError::new(Code::DecodeUnexpectedKind, "kind")),
        None => Err(DecodeError::new(Code::DecodeMissingField, "kind")),
    }
}

/// The kind an undecoded store is counted under: its own `kind` when it can be read,
/// else the list kind, else `SecretStore`.
fn record_kind(item_json: &str, defaults: ItemDefaults<'_>) -> Kind {
    let own_kind = peek_identity(item_json).and_then(|identity| identity.kind);
    match own_kind.as_deref().or(defaults.kind) {
        Some("ClusterSecretStore") => Kind::ClusterSecretStore,
        _ => Kind::SecretStore,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sym;

    fn provider_of(spec: &str) -> Option<String> {
        let wire: WireStoreSpec = from_json(spec).unwrap();
        wire.provider.and_then(|provider| provider.0)
    }

    #[test]
    fn provider_visitor_keeps_only_the_name() {
        assert_eq!(
            provider_of(r#"{"provider": {"vault": {"server": "https://v", "auth": {}}}}"#),
            Some("vault".to_string())
        );
        assert_eq!(provider_of(r#"{"provider": {}}"#), None);
        assert_eq!(provider_of(r#"{"provider": null}"#), None);
        assert_eq!(provider_of("{}"), None);
        assert_eq!(
            provider_of(r#"{"provider": {"aws": {"region": "x"}, "gcpsm": {}}}"#),
            Some("aws".to_string())
        );
    }

    #[test]
    fn provider_must_be_a_map() {
        let error = from_json::<WireStoreSpec>(r#"{"provider": "aws"}"#).unwrap_err();
        assert_eq!(error.code, Code::DecodeInvalidValue);
        assert_eq!(error.json_path, "provider");
    }

    #[test]
    fn kind_sets_the_scope() {
        assert_eq!(store_scope(Some("SecretStore")), Ok(StoreScope::Namespaced));
        assert_eq!(
            store_scope(Some("ClusterSecretStore")),
            Ok(StoreScope::Cluster)
        );
        assert_eq!(
            store_scope(Some("ExternalSecret")).unwrap_err().code,
            Code::DecodeUnexpectedKind
        );
        assert_eq!(
            store_scope(None).unwrap_err().code,
            Code::DecodeMissingField
        );
    }

    #[test]
    fn cluster_store_has_no_namespace() {
        let json = r#"{
            "apiVersion": "external-secrets.io/v1",
            "kind": "ClusterSecretStore",
            "metadata": {"name": "shared", "namespace": "ignored"},
            "spec": {"provider": {"fake": {"data": []}}}
        }"#;
        let store = decode(json, ItemDefaults::default(), &mut Interner::new()).unwrap();
        assert_eq!(store.scope, StoreScope::Cluster);
        assert_eq!(store.kind(), Kind::ClusterSecretStore);
        assert_eq!(store.meta.namespace, None);
        assert_eq!(store.provider, Some(Sym::new("fake")));
    }

    #[test]
    fn unsupported_store_version_is_refused() {
        let json = r#"{
            "apiVersion": "external-secrets.io/v2",
            "kind": "SecretStore",
            "metadata": {"name": "vault", "namespace": "payments"},
            "spec": {"provider": {"vault": {}}}
        }"#;
        let error = decode(json, ItemDefaults::default(), &mut Interner::new()).unwrap_err();
        assert_eq!(error.code, Code::DecodeUnsupportedVersion);
        assert_eq!(error.json_path, "apiVersion");
    }

    #[test]
    fn undecoded_kind_comes_from_the_item_or_the_list() {
        let list_default = ItemDefaults {
            kind: Some("ClusterSecretStore"),
            api_version: None,
        };
        assert_eq!(record_kind("{}", list_default), Kind::ClusterSecretStore);
        assert_eq!(
            record_kind(r#"{"kind":"SecretStore"}"#, list_default),
            Kind::SecretStore
        );
        assert_eq!(
            record_kind("not json", ItemDefaults::default()),
            Kind::SecretStore
        );
    }
}
