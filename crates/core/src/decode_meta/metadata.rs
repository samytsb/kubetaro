//! Secrets and ConfigMaps in `PartialObjectMetadata` form.
//!
//! Every decode runs in two steps:
//! 1. the `kind` and `apiVersion` are read alone (the rest of the object is skipped) and
//!    checked. For a list, the header of every item is checked too, before any item is
//!    decoded. Any mismatch (a full `Secret`, a `SecretList`, one full `Secret` item in a
//!    list) means the server, or a proxy, did not honor the metadata-only request: the
//!    decode stops with [`Code::WatchMetadataUnsupported`] and nothing is decoded or
//!    interned;
//! 2. the object is read into [`WireMetadataObject`], which declares only `metadata`:
//!    `data`, `stringData` and `binaryData` are skipped by serde without allocation.
//!
//! On [`Code::WatchMetadataUnsupported`] the caller stops the watch (or drops the GET
//! result) and never retries with a full read.

use kd_api::{Code, Kind};
use serde::Deserialize;
use serde_json::value::RawValue;

use super::media_type::{METADATA_API_VERSION, METADATA_KIND, METADATA_LIST_KIND};
use crate::model::wire::{WireList, WireMeta, from_json, split_list};
use crate::model::{
    ConfigMapMeta, DecodeError, DecodedList, Interner, KeyNames, Meta, SecretMeta, Undecoded,
};

/// The `kind` and `apiVersion` of an object; every other field is skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireHeader {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    api_version: Option<String>,
}

/// An object in `PartialObjectMetadata` form. Only `metadata` is declared, on purpose:
/// any other field (`data`, `stringData`, `binaryData`, `type`) is never read.
#[derive(Debug, Default, Deserialize)]
struct WireMetadataObject {
    #[serde(default)]
    metadata: WireMeta,
}

/// Whether a missing `kind` or `apiVersion` is accepted.
///
/// A single object (GET, watch event) always carries both. List items may omit them;
/// when they are present they must still be the metadata-only ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MissingHeader {
    Refuse,
    Accept,
}

/// A compact metadata-only type built from sanitized metadata and key names.
trait MetadataOnly: Sized {
    /// The kind recorded for objects that fail to decode.
    const KIND: Kind;

    /// Builds the compact object.
    fn from_parts(meta: Meta, keys: KeyNames) -> Self;
}

impl MetadataOnly for SecretMeta {
    const KIND: Kind = Kind::Secret;

    fn from_parts(meta: Meta, keys: KeyNames) -> Self {
        SecretMeta { meta, keys }
    }
}

impl MetadataOnly for ConfigMapMeta {
    const KIND: Kind = Kind::ConfigMap;

    // ConfigMaps have no `stringData`: their key names come from `f:data` and
    // `f:binaryData`.
    fn from_parts(meta: Meta, keys: KeyNames) -> Self {
        ConfigMapMeta { meta, keys }
    }
}

/// Decodes one Secret in `PartialObjectMetadata` form (a watch event object, or a
/// targeted metadata GET).
///
/// A missing or other `kind` (a full `Secret`) or `apiVersion` (anything but
/// `meta.k8s.io/v1`) gives a [`Code::WatchMetadataUnsupported`] error, at the path `kind`
/// or `apiVersion`, and nothing else is read. The caller must then stop the watch (or
/// drop the GET result) and never retry with a full read.
pub fn decode_secret_meta(json: &str, interner: &mut Interner) -> Result<SecretMeta, DecodeError> {
    decode_metadata_object(json, MissingHeader::Refuse, interner)
}

/// Decodes a `PartialObjectMetadataList` of Secrets.
///
/// A list of another `kind` or `apiVersion` (a full `SecretList`) gives a
/// [`Code::WatchMetadataUnsupported`] error and decodes no item. So does a list with one
/// item of another `kind` or `apiVersion` (path `items[<index>].kind` or
/// `items[<index>].apiVersion`): the header of every item is checked before any item is
/// decoded. Items may omit their `kind` and `apiVersion`. The caller must stop the watch
/// on [`Code::WatchMetadataUnsupported`].
///
/// Items that fail for another reason (an invalid timestamp, a missing name) are
/// recorded in [`DecodedList::undecoded`]; the others are kept.
pub fn decode_secret_meta_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<SecretMeta>, DecodeError> {
    decode_metadata_list(json, interner)
}

/// Decodes one ConfigMap in `PartialObjectMetadata` form (same rules as
/// [`decode_secret_meta`]; key names come from `f:data` and `f:binaryData`).
pub fn decode_config_map_meta(
    json: &str,
    interner: &mut Interner,
) -> Result<ConfigMapMeta, DecodeError> {
    decode_metadata_object(json, MissingHeader::Refuse, interner)
}

/// Decodes a `PartialObjectMetadataList` of ConfigMaps (same rules as
/// [`decode_secret_meta_list`]).
pub fn decode_config_map_meta_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<ConfigMapMeta>, DecodeError> {
    decode_metadata_list(json, interner)
}

/// Checks the header of one object, then decodes its sanitized metadata.
fn decode_metadata_object<T: MetadataOnly>(
    json: &str,
    missing: MissingHeader,
    interner: &mut Interner,
) -> Result<T, DecodeError> {
    let header: WireHeader = from_json(json)?;
    check_object_header(&header, missing)?;
    let object: WireMetadataObject = from_json(json)?;
    // `key_names` borrows the wire metadata, `into_meta` consumes it: keys first.
    let keys = object.metadata.key_names(interner);
    let meta = object.metadata.into_meta(interner)?;
    Ok(T::from_parts(meta, keys))
}

/// Checks the list header and every item header, then decodes each item on its own.
fn decode_metadata_list<T: MetadataOnly>(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<T>, DecodeError> {
    // The items stay raw slices of the input until every header is checked.
    let list = split_list(json)?;
    check_list_header(&list)?;
    check_item_headers(&list.items)?;
    let mut decoded = DecodedList {
        items: Vec::with_capacity(list.items.len()),
        undecoded: Vec::new(),
        resource_version: list.metadata.resource_version.clone(),
    };
    for item in &list.items {
        let item_json = item.get();
        match decode_metadata_object::<T>(item_json, MissingHeader::Accept, interner) {
            Ok(object) => decoded.items.push(object),
            Err(error) => decoded.undecoded.push(Undecoded::from_failure(
                T::KIND,
                item_json,
                &error,
                interner,
            )),
        }
    }
    Ok(decoded)
}

/// One object must be `PartialObjectMetadata` in `meta.k8s.io/v1`; anything else means
/// the server (or a proxy) did not honor the metadata-only request.
fn check_object_header(header: &WireHeader, missing: MissingHeader) -> Result<(), DecodeError> {
    if !header_value_matches(header.kind.as_deref(), METADATA_KIND, missing) {
        return Err(DecodeError::new(Code::WatchMetadataUnsupported, "kind"));
    }
    if !header_value_matches(header.api_version.as_deref(), METADATA_API_VERSION, missing) {
        return Err(DecodeError::new(
            Code::WatchMetadataUnsupported,
            "apiVersion",
        ));
    }
    Ok(())
}

/// Checks the header of every list item before any item is decoded.
///
/// One item of a full kind (`kind: Secret`, `apiVersion: v1`) refuses the whole list,
/// with the path of that item (`items[2].kind`). A missing `kind` or `apiVersion` is
/// accepted. An item whose header cannot be read at all (not a JSON object, a `kind`
/// that is not a string) is skipped here: its own decode fails on the same header and
/// records it as undecoded.
fn check_item_headers(items: &[&RawValue]) -> Result<(), DecodeError> {
    for (index, item) in items.iter().enumerate() {
        let Ok(header) = from_json::<WireHeader>(item.get()) else {
            continue;
        };
        if let Err(error) = check_object_header(&header, MissingHeader::Accept) {
            let item_path = format!("items[{index}].{}", error.json_path);
            return Err(DecodeError::new(error.code, &item_path));
        }
    }
    Ok(())
}

/// A list must be `PartialObjectMetadataList` in `meta.k8s.io/v1`; anything else means
/// the server (or a proxy) did not honor the metadata-only request.
fn check_list_header(list: &WireList<'_>) -> Result<(), DecodeError> {
    let refuse = MissingHeader::Refuse;
    if !header_value_matches(list.kind.as_deref(), METADATA_LIST_KIND, refuse) {
        return Err(DecodeError::new(Code::WatchMetadataUnsupported, "kind"));
    }
    if !header_value_matches(list.api_version.as_deref(), METADATA_API_VERSION, refuse) {
        return Err(DecodeError::new(
            Code::WatchMetadataUnsupported,
            "apiVersion",
        ));
    }
    Ok(())
}

/// Whether a `kind` or `apiVersion` value is the expected one (or missing and accepted).
fn header_value_matches(value: Option<&str>, expected: &str, missing: MissingHeader) -> bool {
    match value {
        Some(value) => value == expected,
        None => missing == MissingHeader::Accept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sym;

    const CONFIG_MAP: &str = r#"{
        "kind": "PartialObjectMetadata",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": "settings",
            "namespace": "payments",
            "managedFields": [
                {"manager": "helm", "fieldsV1": {"f:data": {"f:app.yaml": {}}}},
                {"manager": "kubectl", "fieldsV1": {"f:binaryData": {"f:logo.png": {}}}}
            ]
        }
    }"#;

    #[test]
    fn config_map_keys_come_from_data_and_binary_data() {
        let mut interner = Interner::new();
        let config_map = decode_config_map_meta(CONFIG_MAP, &mut interner).unwrap();
        assert_eq!(config_map.meta.name.as_str(), "settings");
        assert_eq!(
            config_map.keys,
            KeyNames::Known(vec![Sym::new("app.yaml"), Sym::new("logo.png")])
        );
    }

    #[test]
    fn no_managed_fields_gives_unknown_keys() {
        let mut interner = Interner::new();
        let json = r#"{"kind":"PartialObjectMetadata","apiVersion":"meta.k8s.io/v1",
            "metadata":{"name":"db","namespace":"payments"}}"#;
        let secret = decode_secret_meta(json, &mut interner).unwrap();
        assert_eq!(secret.keys, KeyNames::Unknown);
    }

    #[test]
    fn a_single_object_must_carry_its_kind() {
        let mut interner = Interner::new();
        let json = r#"{"apiVersion":"meta.k8s.io/v1","metadata":{"name":"db"}}"#;
        let error = decode_secret_meta(json, &mut interner).unwrap_err();
        assert_eq!(
            error,
            DecodeError::new(Code::WatchMetadataUnsupported, "kind")
        );
    }

    #[test]
    fn another_metadata_version_is_unsupported() {
        let mut interner = Interner::new();
        let json = r#"{"kind":"PartialObjectMetadata","apiVersion":"meta.k8s.io/v1beta1",
            "metadata":{"name":"db"}}"#;
        let error = decode_secret_meta(json, &mut interner).unwrap_err();
        assert_eq!(
            error,
            DecodeError::new(Code::WatchMetadataUnsupported, "apiVersion")
        );
    }

    #[test]
    fn list_items_may_omit_their_kind() {
        let mut interner = Interner::new();
        let json = r#"{"kind":"PartialObjectMetadataList","apiVersion":"meta.k8s.io/v1",
            "metadata":{"resourceVersion":"12"},
            "items":[{"metadata":{"name":"a","namespace":"n"}}]}"#;
        let list = decode_secret_meta_list(json, &mut interner).unwrap();
        assert_eq!(list.items.len(), 1);
        assert!(list.undecoded.is_empty());
        assert_eq!(list.resource_version.as_deref(), Some("12"));
    }

    #[test]
    fn a_list_item_of_another_version_refuses_the_list() {
        let mut interner = Interner::new();
        let json = r#"{"kind":"PartialObjectMetadataList","apiVersion":"meta.k8s.io/v1",
            "items":[{"metadata":{"name":"a","namespace":"n"}},
                {"kind":"PartialObjectMetadata","apiVersion":"v1","metadata":{"name":"b"}}]}"#;
        let error = decode_secret_meta_list(json, &mut interner).unwrap_err();
        assert_eq!(
            error,
            DecodeError::new(Code::WatchMetadataUnsupported, "items[1].apiVersion")
        );
        assert!(interner.is_empty());
    }

    #[test]
    fn a_list_item_with_an_unreadable_kind_is_undecoded() {
        let mut interner = Interner::new();
        let json = r#"{"kind":"PartialObjectMetadataList","apiVersion":"meta.k8s.io/v1",
            "items":[{"kind":5,"metadata":{"name":"a","namespace":"n"}},
                {"metadata":{"name":"b","namespace":"n"}}]}"#;
        let list = decode_secret_meta_list(json, &mut interner).unwrap();
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.undecoded.len(), 1);
        assert_eq!(list.undecoded[0].code, Code::DecodeInvalidValue);
        assert_eq!(list.undecoded[0].json_path, "kind");
    }

    #[test]
    fn a_list_without_kind_is_not_trusted() {
        let mut interner = Interner::new();
        let json = r#"{"items":[{"metadata":{"name":"a"}}]}"#;
        let error = decode_secret_meta_list(json, &mut interner).unwrap_err();
        assert_eq!(
            error,
            DecodeError::new(Code::WatchMetadataUnsupported, "kind")
        );
    }

    #[test]
    fn invalid_json_reports_a_decode_code() {
        let mut interner = Interner::new();
        let error = decode_secret_meta("{not json", &mut interner).unwrap_err();
        assert_eq!(error.code, Code::DecodeInvalidJson);
    }
}
