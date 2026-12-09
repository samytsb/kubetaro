//! ESO API versions: the `apiVersion` of an object, and the version to request, read from
//! the CustomResourceDefinition.

use kd_api::Code;
use serde::Deserialize;

use super::shared::{check_kind, null_as_default};
use crate::model::DecodeError;
use crate::model::eso::EsoVersion;
use crate::model::wire::from_json;

/// The API group of External Secrets Operator.
pub const ESO_GROUP: &str = "external-secrets.io";

/// Versions the decoders support, in order of preference.
const SUPPORTED_VERSIONS: [&str; 2] = ["v1", "v1beta1"];

/// Reads the `apiVersion` of an ESO object (`external-secrets.io/v1`).
///
/// Only the supported versions, `v1` and `v1beta1` (same shape for the fields the core
/// keeps), are accepted. Any other version of the ESO group (`v1alpha1`, a
/// future `v2`) gives `decode.unsupported_version` at `apiVersion`: its fields may have
/// moved, and the tolerant wire structs would then read them as empty without any error.
/// In a list, the object becomes an [`crate::model::Undecoded`] record that keeps the
/// `apiVersion`, so the UI can show "undecoded (v2)". The decoders therefore never
/// produce [`EsoVersion::Other`].
///
/// A missing `apiVersion` gives `decode.missing_field`; another group gives
/// `decode.unsupported_version`.
pub(super) fn object_version(api_version: Option<&str>) -> Result<EsoVersion, DecodeError> {
    let Some(api_version) = api_version else {
        return Err(DecodeError::new(Code::DecodeMissingField, "apiVersion"));
    };
    let unsupported = || DecodeError::new(Code::DecodeUnsupportedVersion, "apiVersion");
    let (group, version) = api_version.split_once('/').ok_or_else(unsupported)?;
    if group != ESO_GROUP {
        return Err(unsupported());
    }
    supported_version(version).ok_or_else(unsupported)
}

/// The [`EsoVersion`] of a supported version name.
fn supported_version(name: &str) -> Option<EsoVersion> {
    match name {
        "v1" => Some(EsoVersion::V1),
        "v1beta1" => Some(EsoVersion::V1beta1),
        _ => None,
    }
}

/// A CustomResourceDefinition, reduced to its group and its versions. The OpenAPI
/// schemas (large) are skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireCrd {
    /// `kind`.
    kind: Option<String>,
    /// `spec`.
    #[serde(deserialize_with = "null_as_default")]
    spec: WireCrdSpec,
}

/// `spec` of a CRD.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireCrdSpec {
    /// `spec.group`.
    group: Option<String>,
    /// `spec.versions`.
    #[serde(deserialize_with = "null_as_default")]
    versions: Vec<WireCrdVersion>,
}

/// One entry of `spec.versions`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireCrdVersion {
    /// `name` (`v1`, `v1beta1`).
    name: Option<String>,
    /// `served`: the API server answers requests in this version.
    served: bool,
    /// `storage`: the version objects are stored in (exactly one per CRD).
    storage: bool,
}

/// Picks the version to request from an ESO CRD.
///
/// 1. The storage version, when it is served and supported: no conversion is needed.
/// 2. Otherwise the first served supported version, `v1` before `v1beta1`: the API
///    server converts objects (a failing conversion shows later as a watch error).
/// 3. Otherwise `decode.unsupported_version` at `spec.versions`.
pub(super) fn preferred_version(crd_json: &str) -> Result<EsoVersion, DecodeError> {
    let crd: WireCrd = from_json(crd_json)?;
    check_kind(crd.kind.as_deref(), "CustomResourceDefinition")?;
    if crd.spec.group.as_deref() != Some(ESO_GROUP) {
        return Err(DecodeError::new(Code::DecodeUnexpectedKind, "spec.group"));
    }
    let served: Vec<&WireCrdVersion> = crd
        .spec
        .versions
        .iter()
        .filter(|version| version.served)
        .collect();

    let storage_name = served
        .iter()
        .find(|version| version.storage)
        .and_then(|version| version.name.as_deref());
    if let Some(version) = storage_name.and_then(supported_version) {
        return Ok(version);
    }

    for name in SUPPORTED_VERSIONS {
        let is_served = served
            .iter()
            .any(|version| version.name.as_deref() == Some(name));
        if let Some(version) = supported_version(name).filter(|_| is_served) {
            return Ok(version);
        }
    }
    Err(DecodeError::new(
        Code::DecodeUnsupportedVersion,
        "spec.versions",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_supported_object_versions() {
        assert_eq!(
            object_version(Some("external-secrets.io/v1")),
            Ok(EsoVersion::V1)
        );
        assert_eq!(
            object_version(Some("external-secrets.io/v1beta1")),
            Ok(EsoVersion::V1beta1)
        );
    }

    #[test]
    fn refuses_other_object_versions() {
        for wrong in [
            // Other versions of the ESO group: older, or newer with moved fields.
            "external-secrets.io/v1alpha1",
            "external-secrets.io/v2",
            "external-secrets.io/V1",
            // Not an ESO apiVersion at all.
            "v1",
            "example.com/v1",
            "generators.external-secrets.io/v1alpha1",
            "external-secrets.io/",
            "external-secrets.io",
        ] {
            let error = object_version(Some(wrong)).unwrap_err();
            assert_eq!(error.code, Code::DecodeUnsupportedVersion, "{wrong}");
            assert_eq!(error.json_path, "apiVersion", "{wrong}");
        }
        let error = object_version(None).unwrap_err();
        assert_eq!(error.code, Code::DecodeMissingField);
        assert_eq!(error.json_path, "apiVersion");
    }

    fn crd(versions: &str) -> String {
        format!(
            r#"{{"apiVersion":"apiextensions.k8s.io/v1","kind":"CustomResourceDefinition",
            "spec":{{"group":"external-secrets.io","versions":[{versions}]}}}}"#
        )
    }

    #[test]
    fn prefers_the_storage_version() {
        let json = crd(r#"{"name":"v1beta1","served":true,"storage":true},
               {"name":"v1","served":true,"storage":false}"#);
        assert_eq!(preferred_version(&json), Ok(EsoVersion::V1beta1));
    }

    #[test]
    fn falls_back_to_a_served_supported_version() {
        let json = crd(r#"{"name":"v2","served":true,"storage":true},
               {"name":"v1beta1","served":true,"storage":false},
               {"name":"v1","served":true,"storage":false}"#);
        assert_eq!(preferred_version(&json), Ok(EsoVersion::V1));
        let not_served = crd(r#"{"name":"v1","served":false,"storage":true},
               {"name":"v1beta1","served":true,"storage":false}"#);
        assert_eq!(preferred_version(&not_served), Ok(EsoVersion::V1beta1));
    }

    #[test]
    fn rejects_unsupported_or_foreign_crds() {
        let json = crd(r#"{"name":"v1alpha1","served":true,"storage":true}"#);
        let error = preferred_version(&json).unwrap_err();
        assert_eq!(error.code, Code::DecodeUnsupportedVersion);
        assert_eq!(error.json_path, "spec.versions");

        let foreign = json.replace("external-secrets.io", "example.com");
        let error = preferred_version(&foreign).unwrap_err();
        assert_eq!(error.code, Code::DecodeUnexpectedKind);
        assert_eq!(error.json_path, "spec.group");

        let not_a_crd = json.replace("CustomResourceDefinition", "ConfigMap");
        let error = preferred_version(&not_a_crd).unwrap_err();
        assert_eq!(error.code, Code::DecodeUnexpectedKind);
        assert_eq!(error.json_path, "kind");
    }
}
