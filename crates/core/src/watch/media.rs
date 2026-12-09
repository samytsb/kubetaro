//! The metadata-only rules shared by LISTs, WATCHes and GETs:
//! which `Content-Type` is acceptable before a body is read, which `kind` a body must
//! have, and which HTTP statuses mean "this server cannot serve the metadata form".
//!
//! The API server answers a metadata request in the metadata form but, on most
//! versions, writes a plain `application/json` `Content-Type` without the `as=`, `g=`
//! and `v=` parameters (they are echoed only by some response writers). So the media
//! type alone cannot prove the metadata form: it only rules out YAML, protobuf, tables
//! and other conversions. The proof is the `kind`, checked on the body and on every
//! object before anything is emitted.

use http::StatusCode;

use crate::decode_meta::{METADATA_KIND, METADATA_LIST_KIND, check_metadata_response};

/// Whether `content_type` is acceptable for a metadata-only response, before the body
/// is read: the metadata media type (list or object form), or plain `application/json`
/// without any `as=` parameter. Never YAML, protobuf or `as=Table`.
///
/// This is only the first half of the check: the caller then requires the metadata
/// `kind` (see [`is_metadata_list_kind`] and [`is_metadata_object_kind`]).
pub(crate) fn metadata_media_type_ok(content_type: &str) -> bool {
    if check_metadata_response(content_type, Some(METADATA_KIND)).is_ok() {
        return true;
    }
    let mut parts = content_type.split(';');
    let essence = parts.next().unwrap_or_default().trim();
    essence.eq_ignore_ascii_case("application/json")
        && parts.all(|part| {
            let name = part.split('=').next().unwrap_or_default().trim();
            !name.eq_ignore_ascii_case("as")
        })
}

/// Whether `content_type` is acceptable for a full object (a GET for the YAML tab):
/// plain `application/json`, without any `as=` parameter (never a table, a metadata
/// form, YAML or protobuf).
pub(crate) fn full_media_type_ok(content_type: &str) -> bool {
    let mut parts = content_type.split(';');
    let essence = parts.next().unwrap_or_default().trim();
    essence.eq_ignore_ascii_case("application/json")
        && parts.all(|part| {
            let name = part.split('=').next().unwrap_or_default().trim();
            !name.eq_ignore_ascii_case("as")
        })
}

/// Whether `kind` is the kind of a metadata-only list page.
pub(crate) fn is_metadata_list_kind(kind: Option<&str>) -> bool {
    kind == Some(METADATA_LIST_KIND)
}

/// Whether `kind` is the kind of one metadata-only object (a GET, a watched object, or
/// an item of a metadata list).
pub(crate) fn is_metadata_object_kind(kind: Option<&str>) -> bool {
    kind == Some(METADATA_KIND)
}

/// Whether `status`, answered to a metadata-only request, means the server (or an
/// aggregated server, or a proxy) cannot serve the metadata form: 406 Not Acceptable
/// or 415 Unsupported Media Type. Such an answer is permanent and never retried with a
/// full read.
pub(crate) fn is_metadata_refusal_status(status: StatusCode) -> bool {
    status == StatusCode::NOT_ACCEPTABLE || status == StatusCode::UNSUPPORTED_MEDIA_TYPE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode_meta::{METADATA_MEDIA_TYPE, METADATA_OBJECT_MEDIA_TYPE};

    #[test]
    fn metadata_media_types() {
        assert!(metadata_media_type_ok("application/json"));
        assert!(metadata_media_type_ok("application/json;charset=utf-8"));
        assert!(metadata_media_type_ok(METADATA_OBJECT_MEDIA_TYPE));
        assert!(metadata_media_type_ok(METADATA_MEDIA_TYPE));
        assert!(!metadata_media_type_ok(
            "application/json;as=Table;g=meta.k8s.io;v=v1"
        ));
        assert!(!metadata_media_type_ok("application/yaml"));
        assert!(!metadata_media_type_ok(
            "application/vnd.kubernetes.protobuf;stream=watch"
        ));
        assert!(!metadata_media_type_ok(""));
    }

    #[test]
    fn full_media_types() {
        assert!(full_media_type_ok("application/json"));
        assert!(full_media_type_ok("application/json; charset=utf-8"));
        assert!(!full_media_type_ok(METADATA_OBJECT_MEDIA_TYPE));
        assert!(!full_media_type_ok(
            "application/json;as=Table;g=meta.k8s.io;v=v1"
        ));
        assert!(!full_media_type_ok("application/yaml"));
        assert!(!full_media_type_ok(""));
    }

    #[test]
    fn kinds_are_exact() {
        assert!(is_metadata_list_kind(Some("PartialObjectMetadataList")));
        assert!(!is_metadata_list_kind(Some("PartialObjectMetadata")));
        assert!(!is_metadata_list_kind(Some("SecretList")));
        assert!(!is_metadata_list_kind(None));
        assert!(is_metadata_object_kind(Some("PartialObjectMetadata")));
        assert!(!is_metadata_object_kind(Some("Secret")));
        assert!(!is_metadata_object_kind(None));
    }

    #[test]
    fn refusal_statuses() {
        assert!(is_metadata_refusal_status(StatusCode::NOT_ACCEPTABLE));
        assert!(is_metadata_refusal_status(
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        ));
        assert!(!is_metadata_refusal_status(StatusCode::BAD_REQUEST));
        assert!(!is_metadata_refusal_status(StatusCode::FORBIDDEN));
    }
}
