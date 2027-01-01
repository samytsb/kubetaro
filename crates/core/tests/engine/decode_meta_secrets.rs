//! Secrets and ConfigMaps as sanitized metadata:
//! no value and no `last-applied-configuration` passes the filter.

use crate::common;
use kd_api::{Code, Kind, ObjectKey};
use kd_core::decode_meta::{
    METADATA_MEDIA_TYPE, check_metadata_response, decode_config_map_meta,
    decode_config_map_meta_list, decode_secret_meta, decode_secret_meta_list,
};
use kd_core::model::{DecodeError, Interner, KeyNames, SecretMeta, State, Sym, Uid};

/// The witness planted in every value that must never be kept.
const WITNESS: &str = "kd-witness";
/// Base64 of the witness, with and without padding.
const WITNESS_BASE64: &str = "a2Qtd2l0bmVzcw";

/// One mebibyte.
const ONE_MIB: usize = 1024 * 1024;

/// Asserts that `text` holds no witness and no trace of the dropped annotations.
fn assert_nothing_retained(text: &str) {
    assert!(!text.contains(WITNESS), "witness found in {text}");
    assert!(
        !text.contains(WITNESS_BASE64),
        "base64 witness found in {text}"
    );
    assert!(
        !text.contains("last-applied"),
        "last-applied found in {text}"
    );
    assert!(!text.contains("example.com/blob"), "blob found in {text}");
}

/// The witness list, with a 1 MiB witness value in the `example.com/blob` annotation of
/// its first item.
fn witness_list_with_large_annotation() -> String {
    let json = common::fixture_as_json("meta/secret-witness.list.yaml");
    let mut list: serde_json::Value = serde_json::from_str(&json).expect("fixture JSON");
    let large_value = format!("{WITNESS} ").repeat(ONE_MIB / (WITNESS.len() + 1));
    list["items"][0]["metadata"]["annotations"]["example.com/blob"] =
        serde_json::Value::String(large_value);
    let inflated = serde_json::to_string(&list).expect("JSON");
    assert!(inflated.len() > ONE_MIB);
    inflated
}

#[test]
fn secret_metadata_keeps_no_value_and_no_last_applied_configuration() {
    let json = witness_list_with_large_annotation();
    let mut interner = Interner::new();
    let list = decode_secret_meta_list(&json, &mut interner).unwrap();

    assert_eq!(list.items.len(), 2);
    assert!(list.undecoded.is_empty());
    assert_eq!(list.resource_version.as_deref(), Some("5001"));

    for secret in &list.items {
        assert_nothing_retained(&format!("{secret:?}"));
        assert_nothing_retained(&format!("{secret:#?}"));
        assert_nothing_retained(&serde_json::to_string(secret).unwrap());
    }
    assert_nothing_retained(&format!("{list:?}"));

    let db = &list.items[0];
    let annotation_keys: Vec<&str> = db
        .meta
        .annotations
        .0
        .iter()
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(annotation_keys, ["kubernetes.io/description"]);
    assert_eq!(
        db.keys,
        KeyNames::Known(vec![Sym::new("password"), Sym::new("user")])
    );

    let token = &list.items[1];
    assert_eq!(
        token
            .meta
            .annotations
            .get("kubernetes.io/service-account.name")
            .map(Sym::as_str),
        Some("api")
    );
    assert_eq!(token.meta.annotations.0.len(), 1);

    // The store goes through the serde form: what it would write holds no witness either.
    let mut state = State::new();
    for secret in list.items {
        state.upsert_secret(secret);
    }
    let stored: Vec<String> = state
        .secrets
        .values()
        .map(|secret| serde_json::to_string(secret).unwrap())
        .collect();
    assert_nothing_retained(&stored.join("\n"));
}

#[test]
fn full_secret_list_is_refused_and_nothing_is_decoded() {
    let json = common::fixture_as_json("meta/secret-full.list.yaml");
    let mut interner = Interner::new();

    // The response check stops a proxied full read before decoding.
    assert_eq!(
        check_metadata_response("application/json", Some("SecretList")),
        Err(Code::WatchMetadataUnsupported)
    );

    let error = decode_secret_meta_list(&json, &mut interner).unwrap_err();
    assert_eq!(
        error,
        DecodeError::new(Code::WatchMetadataUnsupported, "kind")
    );
    assert_nothing_retained(&format!("{error:?}"));
    // Nothing was decoded, so nothing was interned.
    assert!(interner.is_empty());
}

#[test]
fn full_secret_is_refused_without_decoding() {
    let json = common::fixture_as_json("meta/secret-full.yaml");
    let mut interner = Interner::new();
    // A watch event object or a targeted metadata GET: the watch must stop.
    let error = decode_secret_meta(&json, &mut interner).unwrap_err();
    assert_eq!(
        error,
        DecodeError::new(Code::WatchMetadataUnsupported, "kind")
    );
    assert_nothing_retained(&format!("{error:?}"));
    assert!(interner.is_empty());
}

#[test]
fn metadata_list_media_type_and_kind_pass_the_check() {
    let json = common::fixture_as_json("meta/secret-witness.list.yaml");
    let kind = kd_core::model::wire::peek_identity(&json).and_then(|identity| identity.kind);
    assert_eq!(
        check_metadata_response(METADATA_MEDIA_TYPE, kind.as_deref()),
        Ok(())
    );
}

#[test]
fn key_names_are_the_union_of_every_manager() {
    let json = common::fixture_as_json("meta/secret-managed-fields.yaml");
    let mut interner = Interner::new();
    let secret: SecretMeta = decode_secret_meta(&json, &mut interner).unwrap();

    let expected = ["host", "password", "token", "user"].map(Sym::new).to_vec();
    assert_eq!(secret.keys, KeyNames::Known(expected));
    assert_eq!(secret.keys.contains("token"), Some(true));
    assert_eq!(secret.keys.contains("missing"), Some(false));

    let meta = &secret.meta;
    assert_eq!(
        meta.key(Kind::Secret),
        ObjectKey::namespaced(Kind::Secret, "payments", "db")
    );
    assert_eq!(
        meta.uid,
        Uid::parse("6c1f9a2e-0b4d-4e8f-9a1b-2c3d4e5f6a7b").unwrap()
    );
    assert_eq!(
        meta.labels
            .get("reconcile.external-secrets.io/managed")
            .map(Sym::as_str),
        Some("true")
    );
    // Only the allowlisted annotation is kept; the ESO data hash is dropped.
    assert_eq!(meta.annotations.0.len(), 1);
    let owner = meta.direct_owner().unwrap();
    assert_eq!(owner.kind.as_str(), "ExternalSecret");
    assert_eq!(owner.name.as_str(), "db");
    assert!(owner.controller);
}

#[test]
fn keys_are_unknown_when_managed_fields_name_none() {
    let json = common::fixture_as_json("meta/secret-keys-unknown.yaml");
    let mut interner = Interner::new();
    let secret = decode_secret_meta(&json, &mut interner).unwrap();
    assert_eq!(secret.keys, KeyNames::Unknown);
    // A key absence is never asserted on managedFields alone.
    assert_eq!(secret.keys.contains("password"), None);
}

#[test]
fn config_map_keys_include_binary_data() {
    let json = common::fixture_as_json("meta/configmap-binary.yaml");
    let mut interner = Interner::new();
    let config_map = decode_config_map_meta(&json, &mut interner).unwrap();
    assert_eq!(
        config_map.keys,
        KeyNames::Known(vec![Sym::new("app.yaml"), Sym::new("logo.png")])
    );
    assert_eq!(
        config_map
            .meta
            .labels
            .get("app.kubernetes.io/name")
            .map(Sym::as_str),
        Some("api")
    );
}

#[test]
fn config_map_list_keeps_good_items_and_records_the_others() {
    let json = common::fixture_as_json("meta/configmap.list.yaml");
    let mut interner = Interner::new();
    let list = decode_config_map_meta_list(&json, &mut interner).unwrap();

    let names: Vec<&str> = list
        .items
        .iter()
        .map(|item| item.meta.name.as_str())
        .collect();
    assert_eq!(names, ["settings"]);
    assert_eq!(list.items[0].keys, KeyNames::Unknown);
    assert_eq!(list.resource_version.as_deref(), Some("777"));

    let failures: Vec<(Option<&str>, Code, &str)> = list
        .undecoded
        .iter()
        .map(|undecoded| {
            (
                undecoded.name.as_deref(),
                undecoded.code,
                undecoded.json_path.as_str(),
            )
        })
        .collect();
    assert_eq!(
        failures,
        [(
            Some("broken-time"),
            Code::DecodeInvalidTimestamp,
            "metadata.creationTimestamp"
        )]
    );
    assert_eq!(list.undecoded[0].kind, Kind::ConfigMap);
}

#[test]
fn one_full_item_refuses_the_whole_list() {
    let json = common::fixture_as_json("meta/configmap-full-item.list.yaml");
    let mut interner = Interner::new();
    let error = decode_config_map_meta_list(&json, &mut interner).unwrap_err();
    assert_eq!(
        error,
        DecodeError::new(Code::WatchMetadataUnsupported, "items[1].kind")
    );
    assert_nothing_retained(&format!("{error:?}"));
    // Every header is checked first: not even the good first item was decoded.
    assert!(interner.is_empty());
}
