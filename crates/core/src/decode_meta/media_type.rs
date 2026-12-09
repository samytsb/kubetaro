//! The metadata-only media type, and the check of a metadata response before any
//! decoding.

use kd_api::Code;

/// The single media type sent for metadata lists and watches, without fallback.
pub const METADATA_MEDIA_TYPE: &str =
    "application/json;as=PartialObjectMetadataList;g=meta.k8s.io;v=v1";

/// The media type for a metadata GET of one object (targeted GETs from a Pod). Same rule: no fallback to a full read.
pub const METADATA_OBJECT_MEDIA_TYPE: &str =
    "application/json;as=PartialObjectMetadata;g=meta.k8s.io;v=v1";

/// `apiVersion` of the metadata-only forms.
pub const METADATA_API_VERSION: &str = "meta.k8s.io/v1";

/// `kind` of one object in metadata-only form.
pub const METADATA_KIND: &str = "PartialObjectMetadata";

/// `kind` of a list in metadata-only form.
pub const METADATA_LIST_KIND: &str = "PartialObjectMetadataList";

/// The API group named by the `g` parameter of the metadata media type.
const METADATA_GROUP: &str = "meta.k8s.io";

/// The API version named by the `v` parameter of the metadata media type.
const METADATA_VERSION: &str = "v1";

/// Checks a successful metadata response before any decoding.
///
/// - `content_type` must be `application/json` with the parameters
///   `as=PartialObjectMetadata` or `as=PartialObjectMetadataList`, `g=meta.k8s.io` and
///   `v=v1`. Other parameters (`charset=utf-8`) are ignored.
/// - `body_kind` (the `kind` of the body, or of the object of a watch event) must be
///   `PartialObjectMetadata` or `PartialObjectMetadataList`. `None` (no `kind` could be
///   read) is a mismatch.
///
/// The list and single forms are not paired: both are metadata only, and a watch streams
/// single objects. Any mismatch gives [`Code::WatchMetadataUnsupported`]; the caller then
/// stops the watch and never retries with a full read.
///
/// HTTP errors (403, 404, 410) are handled before this check.
pub fn check_metadata_response(content_type: &str, body_kind: Option<&str>) -> Result<(), Code> {
    let media_type_is_metadata = is_metadata_media_type(content_type);
    let body_is_metadata = body_kind.is_some_and(is_metadata_kind);
    if media_type_is_metadata && body_is_metadata {
        Ok(())
    } else {
        Err(Code::WatchMetadataUnsupported)
    }
}

/// Whether `kind` is one of the two metadata-only kinds.
fn is_metadata_kind(kind: &str) -> bool {
    kind == METADATA_KIND || kind == METADATA_LIST_KIND
}

/// The parameters of a media type that matter for the metadata check.
#[derive(Debug, Default)]
struct MetadataParameters<'a> {
    as_kind: Option<&'a str>,
    group: Option<&'a str>,
    version: Option<&'a str>,
}

/// Whether `content_type` is the JSON metadata-only media type.
///
/// The type, the subtype and the parameter names compare without case; the values compare
/// exactly, once trimmed and unquoted. A repeated `as`, `g` or `v` parameter is refused.
fn is_metadata_media_type(content_type: &str) -> bool {
    let mut parts = content_type.split(';');
    let essence = parts.next().unwrap_or_default().trim();
    if !essence.eq_ignore_ascii_case("application/json") {
        return false;
    }
    let Some(parameters) = read_parameters(parts) else {
        return false;
    };
    parameters.as_kind.is_some_and(is_metadata_kind)
        && parameters.group == Some(METADATA_GROUP)
        && parameters.version == Some(METADATA_VERSION)
}

/// Reads the `as`, `g` and `v` parameters; `None` when one of them is repeated.
fn read_parameters<'a>(parts: impl Iterator<Item = &'a str>) -> Option<MetadataParameters<'a>> {
    let mut parameters = MetadataParameters::default();
    for part in parts {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim().trim_matches('"');
        let slot = if name.eq_ignore_ascii_case("as") {
            &mut parameters.as_kind
        } else if name.eq_ignore_ascii_case("g") {
            &mut parameters.group
        } else if name.eq_ignore_ascii_case("v") {
            &mut parameters.version
        } else {
            continue;
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(value);
    }
    Some(parameters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_media_types_the_core_sends() {
        assert_eq!(
            check_metadata_response(METADATA_MEDIA_TYPE, Some(METADATA_LIST_KIND)),
            Ok(())
        );
        assert_eq!(
            check_metadata_response(METADATA_OBJECT_MEDIA_TYPE, Some(METADATA_KIND)),
            Ok(())
        );
    }

    #[test]
    fn accepts_case_spaces_quotes_and_extra_parameters() {
        let content_type = "Application/JSON; charset=utf-8; AS=\"PartialObjectMetadataList\"; g=meta.k8s.io; v=v1";
        assert_eq!(
            check_metadata_response(content_type, Some(METADATA_LIST_KIND)),
            Ok(())
        );
    }

    #[test]
    fn a_watch_stream_of_single_objects_is_accepted() {
        assert_eq!(
            check_metadata_response(METADATA_MEDIA_TYPE, Some(METADATA_KIND)),
            Ok(())
        );
    }

    #[test]
    fn refuses_a_full_read_behind_a_proxy() {
        let unsupported = Err(Code::WatchMetadataUnsupported);
        assert_eq!(
            check_metadata_response("application/json", Some("SecretList")),
            unsupported
        );
        assert_eq!(
            check_metadata_response(METADATA_MEDIA_TYPE, Some("SecretList")),
            unsupported
        );
        assert_eq!(
            check_metadata_response("application/json", Some(METADATA_LIST_KIND)),
            unsupported
        );
    }

    #[test]
    fn refuses_other_media_types_and_parameters() {
        let unsupported = Err(Code::WatchMetadataUnsupported);
        let cases = [
            "application/yaml;as=PartialObjectMetadataList;g=meta.k8s.io;v=v1",
            "application/vnd.kubernetes.protobuf;as=PartialObjectMetadataList;g=meta.k8s.io;v=v1",
            "application/json;as=Table;g=meta.k8s.io;v=v1",
            "application/json;as=PartialObjectMetadataList;g=meta.k8s.io;v=v1beta1",
            "application/json;as=PartialObjectMetadataList;v=v1",
            "application/json;as=PartialObjectMetadataList;as=Secret;g=meta.k8s.io;v=v1",
            "",
        ];
        for content_type in cases {
            assert_eq!(
                check_metadata_response(content_type, Some(METADATA_LIST_KIND)),
                unsupported,
                "{content_type}"
            );
        }
    }

    #[test]
    fn a_body_without_kind_is_refused() {
        assert_eq!(
            check_metadata_response(METADATA_MEDIA_TYPE, None),
            Err(Code::WatchMetadataUnsupported)
        );
    }
}
