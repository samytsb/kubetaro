//! Small helpers shared by the ESO decoders.

use kd_api::{Code, Kind};
use serde::{Deserialize, Deserializer};

use crate::model::{DecodeError, Interner, Meta, Sym, Undecoded};

/// What a list says about its items.
///
/// The API server may leave `kind` and `apiVersion` out of list items; the decoders then
/// use the values of the list. A single object has no defaults (`ItemDefaults::default()`).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ItemDefaults<'a> {
    /// The item kind, derived from the list kind (`SecretStoreList` gives `SecretStore`).
    pub kind: Option<&'a str>,
    /// The `apiVersion` of the list.
    pub api_version: Option<&'a str>,
}

/// Reads a field that may be `null` as its default value.
///
/// Kubernetes sometimes writes an empty list or object as `null`; a plain
/// `#[serde(default)]` only covers a missing field, not a `null` one.
pub(super) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    let value = Option::<T>::deserialize(deserializer)?;
    Ok(value.unwrap_or_default())
}

/// Returns the value of a required field, or a `decode.missing_field` error at
/// `json_path`.
pub(super) fn required<T>(value: Option<T>, json_path: &str) -> Result<T, DecodeError> {
    value.ok_or_else(|| DecodeError::new(Code::DecodeMissingField, json_path))
}

/// Checks that `kind`, when it is present, is `expected`.
///
/// A missing `kind` is accepted: the caller already knows what it asked for.
pub(super) fn check_kind(kind: Option<&str>, expected: &str) -> Result<(), DecodeError> {
    match kind {
        Some(found) if found != expected => {
            Err(DecodeError::new(Code::DecodeUnexpectedKind, "kind"))
        }
        _ => Ok(()),
    }
}

/// Interns an optional string, treating an empty string as "not set" (ESO writes `""`
/// for some unset references).
pub(super) fn intern_non_empty(text: Option<&str>, interner: &mut Interner) -> Option<Sym> {
    let text = text.filter(|text| !text.is_empty())?;
    Some(interner.intern(text))
}

/// Checks that the metadata of a namespaced object has a namespace.
///
/// Without one, the object key would look cluster-scoped and could collide with a
/// ClusterSecretStore, so the object is reported as undecoded instead.
pub(super) fn require_namespace(meta: &Meta) -> Result<(), DecodeError> {
    let has_namespace = meta
        .namespace
        .as_ref()
        .is_some_and(|namespace| !namespace.is_empty());
    if has_namespace {
        Ok(())
    } else {
        Err(DecodeError::new(
            Code::DecodeMissingField,
            "metadata.namespace",
        ))
    }
}

/// Builds the [`Undecoded`] record of a list item that failed to decode.
///
/// When the item has no `apiVersion` of its own, the list `apiVersion` is recorded, so
/// that the UI can still show "undecoded (vX)".
pub(super) fn undecoded_record(
    kind: Kind,
    item_json: &str,
    error: &DecodeError,
    defaults: ItemDefaults<'_>,
    interner: &mut Interner,
) -> Undecoded {
    let mut record = Undecoded::from_failure(kind, item_json, error, interner);
    if !kind.is_namespaced() {
        // A stray `metadata.namespace` on a ClusterSecretStore must not move the record
        // out of the cluster-wide scope (a decoded store drops it too).
        record.namespace = None;
    }
    if record.api_version.is_none() {
        record.api_version = interner.intern_opt(defaults.api_version);
    }
    record
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_kind_accepts_missing_or_expected_kind() {
        assert!(check_kind(None, "ExternalSecret").is_ok());
        assert!(check_kind(Some("ExternalSecret"), "ExternalSecret").is_ok());
        let error = check_kind(Some("Secret"), "ExternalSecret").unwrap_err();
        assert_eq!(error.code, Code::DecodeUnexpectedKind);
        assert_eq!(error.json_path, "kind");
    }

    #[test]
    fn empty_strings_are_not_interned() {
        let mut interner = Interner::new();
        assert_eq!(intern_non_empty(Some(""), &mut interner), None);
        assert_eq!(intern_non_empty(None, &mut interner), None);
        assert_eq!(
            intern_non_empty(Some("db"), &mut interner),
            Some(Sym::new("db"))
        );
    }

    #[test]
    fn namespace_is_required() {
        let mut meta = Meta::default();
        assert_eq!(
            require_namespace(&meta).unwrap_err().json_path,
            "metadata.namespace"
        );
        meta.namespace = Some(Sym::new(""));
        assert!(require_namespace(&meta).is_err());
        meta.namespace = Some(Sym::new("payments"));
        assert!(require_namespace(&meta).is_ok());
    }
}
