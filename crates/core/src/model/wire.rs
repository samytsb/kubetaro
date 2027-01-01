//! Shared wire structures: the single metadata sanitizer used by every decoder.
//!
//! Decoders deserialize a cluster object in two steps:
//! 1. into a *wire* struct that declares only the fields the core keeps. serde skips every
//!    other field (Secret `data`, provider configuration, template bodies, env `value`)
//!    without allocating it, and [`WireMeta`] skips every annotation value outside the
//!    allowlist with [`serde::de::IgnoredAny`];
//! 2. into the compact model type, interning strings with the engine [`Interner`].
//!
//! Errors are reported as a [`DecodeError`]: a code and a JSON path, never the serde text.

use std::collections::BTreeMap;
use std::fmt;

use kd_api::Code;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;

use super::interner::{Interner, Sym};
use super::meta::{KeyNames, Meta, OwnerRef, Pairs, is_allowed_annotation};
use super::time::parse_rfc3339_millis;
use super::uid::Uid;
use super::undecoded::DecodeError;

/// Deserializes `json` into `T`, reporting failures as a [`DecodeError`] with the JSON
/// path of the failing field.
pub fn from_json<'a, T: Deserialize<'a>>(json: &'a str) -> Result<T, DecodeError> {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    let value =
        serde_path_to_error::deserialize(&mut deserializer).map_err(DecodeError::from_serde)?;
    // Only whitespace may follow the value: a corrupted or concatenated line is refused.
    deserializer
        .end()
        .map_err(|_| DecodeError::new(Code::DecodeInvalidJson, ""))?;
    Ok(value)
}

/// The `kind`, `apiVersion`, name and namespace of an object, read without decoding the
/// rest (used to label undecoded objects and to check the `kind` before decoding).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireIdentity {
    /// `kind`.
    #[serde(default)]
    pub kind: Option<String>,
    /// `apiVersion`.
    #[serde(default)]
    pub api_version: Option<String>,
    /// `metadata.name` and `metadata.namespace`.
    #[serde(default)]
    pub metadata: WireIdentityMeta,
}

/// Name and namespace part of [`WireIdentity`].
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WireIdentityMeta {
    /// `metadata.name`.
    #[serde(default)]
    pub name: Option<String>,
    /// `metadata.namespace`.
    #[serde(default)]
    pub namespace: Option<String>,
}

/// Reads the identity of an object; `None` when the JSON is not an object.
pub fn peek_identity(json: &str) -> Option<WireIdentity> {
    serde_json::from_str(json).ok()
}

/// A list response (`PodList`, `PartialObjectMetadataList`) split into raw items, so that
/// each item is decoded on its own and one bad item does not lose the others.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireList<'a> {
    /// `kind` of the list.
    #[serde(default)]
    pub kind: Option<String>,
    /// `apiVersion` of the list.
    #[serde(default)]
    pub api_version: Option<String>,
    /// `metadata.resourceVersion`.
    #[serde(default)]
    pub metadata: WireListMeta,
    /// The raw items, borrowed from the input.
    #[serde(borrow, default)]
    pub items: Vec<&'a RawValue>,
}

/// Metadata of a list.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireListMeta {
    /// `resourceVersion` of the list (resume token only, never an order).
    #[serde(default)]
    pub resource_version: Option<String>,
    /// `continue`: the token of the next page.
    #[serde(rename = "continue", default)]
    pub continue_token: Option<String>,
}

/// Splits a list response into raw items.
pub fn split_list(json: &str) -> Result<WireList<'_>, DecodeError> {
    from_json(json)
}

/// The `metadata` of any object, as sent by the API server.
///
/// Annotation values outside [`super::meta::ANNOTATION_ALLOWLIST`] and every field of
/// `managedFields` except the key names of `f:data`, `f:stringData` and `f:binaryData`
/// are skipped without allocation.
///
/// A `null` collection (labels, annotations, owner references, managed fields, the
/// `fieldsV1` key maps), a `null` label or annotation value and a `null` owner kind or
/// name read like a missing one: some clients write `null` for an empty value.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireMeta {
    /// `name`.
    #[serde(default)]
    pub name: Option<String>,
    /// `namespace`.
    #[serde(default)]
    pub namespace: Option<String>,
    /// `uid`.
    #[serde(default)]
    pub uid: Option<String>,
    /// `resourceVersion` (compared only: a change of an open Secret hides its values).
    #[serde(default)]
    pub resource_version: Option<String>,
    /// `labels`; a `null` value reads like a missing label.
    #[serde(default, deserialize_with = "null_as_default")]
    pub labels: BTreeMap<String, Option<String>>,
    /// `annotations`, allowlisted values only.
    #[serde(default, deserialize_with = "null_as_default")]
    pub annotations: AllowlistedAnnotations,
    /// `ownerReferences`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner_references: Vec<WireOwnerRef>,
    /// `creationTimestamp`.
    #[serde(default)]
    pub creation_timestamp: Option<String>,
    /// `deletionTimestamp`.
    #[serde(default)]
    pub deletion_timestamp: Option<String>,
    /// `managedFields`, reduced to key names.
    #[serde(default, deserialize_with = "null_as_default")]
    pub managed_fields: Vec<WireManagedFields>,
}

/// One `ownerReferences` entry.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireOwnerRef {
    /// `kind`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    /// `name`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    /// `uid`.
    #[serde(default)]
    pub uid: Option<String>,
    /// `controller`.
    #[serde(default)]
    pub controller: Option<bool>,
}

/// One `managedFields` entry: only `fieldsV1` is read.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireManagedFields {
    /// `fieldsV1`.
    #[serde(default)]
    pub fields_v1: Option<WireFieldsV1>,
}

/// The parts of `fieldsV1` that name keys. Each map key looks like `f:password`; the
/// nested values are skipped.
#[derive(Debug, Default, Deserialize)]
pub struct WireFieldsV1 {
    /// `f:data`.
    #[serde(default, rename = "f:data", deserialize_with = "null_as_default")]
    pub data: BTreeMap<String, IgnoredAny>,
    /// `f:stringData` (server-side apply).
    #[serde(default, rename = "f:stringData", deserialize_with = "null_as_default")]
    pub string_data: BTreeMap<String, IgnoredAny>,
    /// `f:binaryData` (ConfigMaps).
    #[serde(default, rename = "f:binaryData", deserialize_with = "null_as_default")]
    pub binary_data: BTreeMap<String, IgnoredAny>,
}

/// Reads a `null` like a missing field: the default value of `T`.
///
/// `#[serde(default)]` alone covers a missing field only; serde reports a `null` as a
/// type error for a map, a sequence or a string.
pub fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    let value = Option::<T>::deserialize(deserializer)?;
    Ok(value.unwrap_or_default())
}

/// The number of the version of a Deployment. Read as a number for [`crate::changes`], and
/// never kept with the annotations of an object.
const REVISION_ANNOTATION: &str = "deployment.kubernetes.io/revision";

/// Annotations reduced to the allowlist, then the number in [`REVISION_ANNOTATION`]; other
/// values are never allocated.
#[derive(Debug, Default)]
pub struct AllowlistedAnnotations(pub Vec<(String, String)>, pub Option<u32>);

impl<'de> Deserialize<'de> for AllowlistedAnnotations {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(AnnotationsVisitor)
    }
}

struct AnnotationsVisitor;

impl<'de> Visitor<'de> for AnnotationsVisitor {
    type Value = AllowlistedAnnotations;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a map of annotations")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut kept = Vec::new();
        let mut revision = None;
        while let Some(key) = map.next_key::<String>()? {
            if is_allowed_annotation(&key) {
                // A `null` value reads like a missing annotation.
                let value: Option<String> = map.next_value()?;
                if let Some(value) = value {
                    kept.push((key, value));
                }
            } else if key == REVISION_ANNOTATION {
                revision = map
                    .next_value::<Option<String>>()?
                    .and_then(|value| value.parse().ok());
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(AllowlistedAnnotations(kept, revision))
    }
}

impl WireMeta {
    /// Converts into the compact [`Meta`], interning strings.
    ///
    /// `name` is required. A missing `uid` gives [`Uid::NIL`], a missing
    /// `creationTimestamp` gives 0.
    pub fn into_meta(self, interner: &mut Interner) -> Result<Meta, DecodeError> {
        let name = self
            .name
            .ok_or_else(|| DecodeError::new(Code::DecodeMissingField, "metadata.name"))?;
        let uid = parse_optional_uid(self.uid.as_deref(), "metadata.uid")?;
        let created_at = match self.creation_timestamp.as_deref() {
            Some(text) => parse_time(text, "metadata.creationTimestamp")?,
            None => 0,
        };
        let deleted_at = match self.deletion_timestamp.as_deref() {
            Some(text) => Some(parse_time(text, "metadata.deletionTimestamp")?),
            None => None,
        };
        let mut owner_references = Vec::with_capacity(self.owner_references.len());
        for (index, owner) in self.owner_references.into_iter().enumerate() {
            let path = format!("metadata.ownerReferences[{index}].uid");
            owner_references.push(OwnerRef {
                kind: interner.intern(&owner.kind),
                name: interner.intern(&owner.name),
                uid: parse_optional_uid(owner.uid.as_deref(), &path)?,
                controller: owner.controller.unwrap_or(false),
            });
        }
        Ok(Meta {
            name: interner.intern(&name),
            namespace: interner.intern_opt(self.namespace.as_deref()),
            uid,
            labels: intern_pairs(present_values(self.labels), interner),
            annotations: intern_pairs(self.annotations.0, interner),
            owner_references,
            created_at,
            deleted_at,
        })
    }

    /// The key names found in `managedFields` (union of every manager).
    pub fn key_names(&self, interner: &mut Interner) -> KeyNames {
        let mut names: Vec<Sym> = Vec::new();
        for entry in &self.managed_fields {
            let Some(fields) = &entry.fields_v1 else {
                continue;
            };
            let all_keys = fields
                .data
                .keys()
                .chain(fields.string_data.keys())
                .chain(fields.binary_data.keys());
            for field in all_keys {
                if let Some(key) = field.strip_prefix("f:") {
                    names.push(interner.intern(key));
                }
            }
        }
        if names.is_empty() {
            return KeyNames::Unknown;
        }
        names.sort();
        names.dedup();
        KeyNames::Known(names)
    }
}

/// The pairs whose value is not `null`.
fn present_values(
    pairs: BTreeMap<String, Option<String>>,
) -> impl Iterator<Item = (String, String)> {
    pairs
        .into_iter()
        .filter_map(|(key, value)| value.map(|value| (key, value)))
}

fn intern_pairs<I>(pairs: I, interner: &mut Interner) -> Pairs
where
    I: IntoIterator<Item = (String, String)>,
{
    let mut interned: Vec<(Sym, Sym)> = pairs
        .into_iter()
        .map(|(key, value)| (interner.intern(&key), interner.intern(&value)))
        .collect();
    interned.sort();
    Pairs(interned)
}

/// Parses an RFC 3339 timestamp, reporting `json_path` on failure.
pub fn parse_time(text: &str, json_path: &str) -> Result<kd_api::UnixMillis, DecodeError> {
    parse_rfc3339_millis(text)
        .map_err(|_| DecodeError::new(Code::DecodeInvalidTimestamp, json_path))
}

/// Parses an optional UID, `None` giving [`Uid::NIL`], reporting `json_path` on failure.
pub fn parse_optional_uid(text: Option<&str>, json_path: &str) -> Result<Uid, DecodeError> {
    match text {
        Some(text) => {
            Uid::parse(text).map_err(|_| DecodeError::new(Code::DecodeInvalidUid, json_path))
        }
        None => Ok(Uid::NIL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_data_after_the_object_is_refused() {
        let error = from_json::<WireIdentity>(r#"{"metadata":{"name":"a"}} garbage"#).unwrap_err();
        assert_eq!(error, DecodeError::new(Code::DecodeInvalidJson, ""));
        let two_objects = r#"{"metadata":{"name":"a"}}{"metadata":{"name":"b"}}"#;
        assert!(from_json::<WireIdentity>(two_objects).is_err());
        assert!(from_json::<WireIdentity>("{\"metadata\":{\"name\":\"a\"}}\n ").is_ok());
    }

    #[derive(Debug, Deserialize)]
    struct Object {
        metadata: WireMeta,
    }

    const SECRET_METADATA: &str = r#"{
        "kind": "PartialObjectMetadata",
        "apiVersion": "meta.k8s.io/v1",
        "metadata": {
            "name": "db",
            "namespace": "payments",
            "uid": "0f8e6a1c-3b2d-4c5e-9f10-a1b2c3d4e5f6",
            "creationTimestamp": "2026-11-14T08:00:00Z",
            "labels": {"app": "api"},
            "annotations": {
                "kubectl.kubernetes.io/last-applied-configuration": "{\"data\":{\"password\":\"d2l0bmVzcw==\"}}",
                "kubernetes.io/description": "database",
                "kubectl.kubernetes.io/default-container": "main"
            },
            "managedFields": [
                {"manager": "kubectl", "fieldsV1": {"f:data": {".": {}, "f:password": {}}}},
                {"manager": "eso", "fieldsV1": {"f:stringData": {"f:user": {}}}}
            ]
        }
    }"#;

    #[test]
    fn keeps_allowlisted_annotations_only() {
        let mut interner = Interner::new();
        let object: Object = from_json(SECRET_METADATA).unwrap();
        let keys = object.metadata.key_names(&mut interner);
        let meta = object.metadata.into_meta(&mut interner).unwrap();
        let kept: Vec<(&str, &str)> = (meta.annotations.0.iter())
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        assert_eq!(
            kept,
            [
                // The files of the Pod start in the container it names.
                ("kubectl.kubernetes.io/default-container", "main"),
                ("kubernetes.io/description", "database"),
            ]
        );
        assert_eq!(
            keys,
            KeyNames::Known(vec![Sym::new("password"), Sym::new("user")])
        );
        let debug = format!("{meta:?}");
        assert!(!debug.contains("d2l0bmVzcw=="));
        assert!(!debug.contains("last-applied"));
    }

    #[test]
    fn reports_json_path_of_bad_field() {
        let error = from_json::<Object>(r#"{"metadata": {"labels": {"app": 3}}}"#).unwrap_err();
        assert_eq!(error.code, Code::DecodeInvalidValue);
        assert_eq!(error.json_path, "metadata.labels.app");
    }

    #[test]
    fn split_list_keeps_items_raw() {
        let list = split_list(
            r#"{"kind":"PodList","metadata":{"resourceVersion":"7"},"items":[{"a":1},{"b":2}]}"#,
        )
        .unwrap();
        assert_eq!(list.items.len(), 2);
        assert_eq!(list.metadata.resource_version.as_deref(), Some("7"));
    }
}
