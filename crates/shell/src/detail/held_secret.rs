//! The YAML tab of a Secret whose full GET was refused (403): the metadata the host
//! already holds, with the "values not readable" note (`metadata_only`). No second
//! GET: Kubernetes RBAC checks the verb (`get secrets`), never the `Accept` header, so
//! an account refused the full GET is refused a metadata GET of the same Secret too.
//!
//! The metadata comes from, in order: the object of the generic detail open on that
//! Secret (its metadata GET, sanitized), the engine's `SecretMeta`, a row of a running
//! generic table, else the key alone (its name and namespace). It is rendered with
//! [`kd_core::yaml::object_yaml`], the metadata-only rule: `apiVersion`, `kind` and
//! `metadata` (no `managedFields`, annotations of the allowlist only), never `data`.

use kd_api::resources::GenericRow;
use kd_api::{Kind, ObjectKey, UnixMillis, YamlText};
use kd_core::model::State;
use kd_core::model::meta::Meta;
use kd_core::model::uid::Uid;
use kd_core::yaml::object_yaml;
use serde_json::{Map, Value, json};

use super::YamlOutcome;
use crate::kinds::KindHost;

/// The answer to [`YamlOutcome::SecretForbidden`] for the Secret `key`: what the host
/// holds of its metadata, as YAML, `metadata_only`.
pub(crate) fn fallback(state: &State, kinds: &KindHost, key: &ObjectKey) -> YamlOutcome {
    YamlOutcome::Ready {
        text: metadata_yaml(key, held_metadata(state, kinds, key)),
        metadata_only: true,
        base: None,
    }
}

/// The metadata the host holds of the Secret `key`, shaped as the API server sends it
/// (the `metadata` of a `PartialObjectMetadata`); `None` when it holds nothing.
fn held_metadata(state: &State, kinds: &KindHost, key: &ObjectKey) -> Option<Value> {
    if let Some(metadata) = kinds
        .detail_object(key)
        .and_then(|object| object.get("metadata"))
    {
        return Some(metadata.clone());
    }
    if let Some(secret) = state.secrets.get(key) {
        return Some(meta_json(&secret.meta));
    }
    kinds
        .held_rows()
        .find(|(_, row)| &row.key == key)
        .map(|(_, row)| row_json(row))
}

/// The YAML of a Secret with `metadata` only (else the name and namespace of `key`).
pub(crate) fn metadata_yaml(key: &ObjectKey, metadata: Option<Value>) -> YamlText {
    let metadata = metadata.unwrap_or_else(|| Value::Object(key_map(key)));
    object_yaml(Kind::Secret, &json!({ "metadata": metadata }))
}

/// `name` and `namespace` of `key`.
fn key_map(key: &ObjectKey) -> Map<String, Value> {
    let mut metadata = Map::new();
    metadata.insert("name".to_string(), json!(key.name));
    if let Some(namespace) = &key.namespace {
        metadata.insert("namespace".to_string(), json!(namespace));
    }
    metadata
}

/// The metadata of the engine's model of an object.
fn meta_json(meta: &Meta) -> Value {
    let mut metadata = Map::new();
    metadata.insert("name".to_string(), json!(meta.name.as_str()));
    if let Some(namespace) = &meta.namespace {
        metadata.insert("namespace".to_string(), json!(namespace.as_str()));
    }
    if meta.uid != Uid::NIL {
        metadata.insert("uid".to_string(), json!(meta.uid.to_string()));
    }
    insert_time(&mut metadata, "creationTimestamp", Some(meta.created_at));
    insert_time(&mut metadata, "deletionTimestamp", meta.deleted_at);
    insert_pairs(
        &mut metadata,
        "labels",
        meta.labels
            .0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    insert_pairs(
        &mut metadata,
        "annotations",
        meta.annotations
            .0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    let owners: Vec<Value> = meta
        .owner_references
        .iter()
        .map(|owner| {
            json!({
                "kind": owner.kind.as_str(),
                "name": owner.name.as_str(),
                "uid": owner.uid.to_string(),
                "controller": owner.controller,
            })
        })
        .collect();
    if !owners.is_empty() {
        metadata.insert("ownerReferences".to_string(), Value::Array(owners));
    }
    Value::Object(metadata)
}

/// The metadata of a row of a generic table.
fn row_json(row: &GenericRow) -> Value {
    let mut metadata = key_map(&row.key);
    if let Some(uid) = &row.uid {
        metadata.insert("uid".to_string(), json!(uid));
    }
    if let Some(version) = &row.resource_version {
        metadata.insert("resourceVersion".to_string(), json!(version));
    }
    insert_time(&mut metadata, "creationTimestamp", row.created_at);
    insert_pairs(
        &mut metadata,
        "labels",
        row.labels
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
    );
    let owners: Vec<Value> = row
        .owners
        .iter()
        .map(|owner| {
            json!({
                "kind": owner.kind,
                "name": owner.name,
                "uid": owner.uid,
                "controller": owner.controller,
            })
        })
        .collect();
    if !owners.is_empty() {
        metadata.insert("ownerReferences".to_string(), Value::Array(owners));
    }
    Value::Object(metadata)
}

/// `name: <RFC 3339>` when `at` is a known time.
fn insert_time(metadata: &mut Map<String, Value>, name: &str, at: Option<UnixMillis>) {
    let Some(at) = at.filter(|at| *at > 0) else {
        return;
    };
    if let Ok(timestamp) = jiff::Timestamp::from_millisecond(at) {
        metadata.insert(name.to_string(), json!(timestamp.to_string()));
    }
}

/// `name: {key: value, ...}` when there is a pair.
fn insert_pairs<'a>(
    metadata: &mut Map<String, Value>,
    name: &str,
    pairs: impl Iterator<Item = (&'a str, &'a str)>,
) {
    let map: Map<String, Value> = pairs
        .map(|(key, value)| (key.to_string(), json!(value)))
        .collect();
    if !map.is_empty() {
        metadata.insert(name.to_string(), Value::Object(map));
    }
}

#[cfg(test)]
mod tests {
    use kd_core::model::meta::{OwnerRef, Pairs};

    use super::*;

    fn secret_key() -> ObjectKey {
        ObjectKey::namespaced(Kind::Secret, "payments", "db")
    }

    #[test]
    fn the_key_alone_gives_a_secret_with_its_name() {
        let text = metadata_yaml(&secret_key(), None);
        assert_eq!(
            text.as_str(),
            "apiVersion: v1\nkind: Secret\nmetadata:\n  name: db\n  namespace: payments\n"
        );
    }

    #[test]
    fn the_engine_metadata_shows_as_the_server_sends_it() {
        let meta = Meta {
            name: "db".into(),
            namespace: Some("payments".into()),
            uid: Uid::parse("8b3e0c4a-5d6f-4a71-8c1d-2e3f4a5b6c7d").expect("a uid"),
            labels: Pairs(vec![("app".into(), "api".into())]),
            owner_references: vec![OwnerRef {
                kind: "ExternalSecret".into(),
                name: "db".into(),
                uid: Uid::parse("9c4f1d5b-6e7a-4b82-9d2e-3f4a5b6c7d8e").expect("a uid"),
                controller: true,
            }],
            created_at: 1_796_630_400_000,
            ..Meta::default()
        };
        let text = metadata_yaml(&secret_key(), Some(meta_json(&meta)));
        let text = text.as_str();
        assert!(
            text.starts_with("apiVersion: v1\nkind: Secret\nmetadata:\n"),
            "{text}"
        );
        for part in [
            "name: db",
            "namespace: payments",
            "uid: \"8b3e0c4a-5d6f-4a71-8c1d-2e3f4a5b6c7d\"",
            "app: api",
            "kind: ExternalSecret",
            "creationTimestamp:",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    #[test]
    fn held_metadata_never_shows_more_than_metadata() {
        // A careless detail object: what the tab never shows stays out.
        let metadata = json!({
            "name": "db",
            "namespace": "payments",
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration":
                    "{\"data\":{\"dsn\":\"kd-witness-held\"}}",
            },
            "managedFields": [{"manager": "kubectl"}],
        });
        let text = metadata_yaml(&secret_key(), Some(metadata));
        let text = text.as_str();
        assert!(!text.contains("kd-witness-held"), "{text}");
        assert!(!text.contains("managedFields"), "{text}");
        assert!(!text.contains("\ndata:"), "{text}");
    }
}
