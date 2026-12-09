//! Building the LIST, WATCH and GET requests with `kube::core::Request`, with exactly one
//! `Accept` media type (never a fallback list).

use http::{HeaderValue, header};
use kube_core::Request;
use kube_core::params::{GetParams, ListParams, WatchParams};

use crate::decode_meta::{METADATA_MEDIA_TYPE, METADATA_OBJECT_MEDIA_TYPE};
use crate::live::{ApiRequest, ResourceSpec};

use super::WatchConfig;

/// `Accept` of every request for a full (not metadata-only) resource.
const JSON_MEDIA_TYPE: &str = "application/json";

/// A request that kube-core refused to build (an invalid selector or parameter).
#[derive(Debug)]
pub(crate) struct BuildError;

impl From<kube_core::request::Error> for BuildError {
    fn from(_: kube_core::request::Error) -> Self {
        BuildError
    }
}

/// One page of the initial list: `limit` (the page size, or less
/// after a page that was too large), the `continue` token of the previous page, and
/// **no `resourceVersion`** (a quorum read, never `resourceVersion=0`).
pub(crate) fn list_page(
    collection: &str,
    resource: &ResourceSpec,
    config: &WatchConfig,
    limit: u32,
    continue_token: Option<String>,
) -> Result<ApiRequest, BuildError> {
    let params = ListParams {
        label_selector: config.label_selector.clone(),
        field_selector: config.field_selector.clone(),
        limit: Some(limit),
        continue_token,
        resource_version: None,
        version_match: None,
        ..ListParams::default()
    };
    let request = Request::new(collection);
    let mut built = if resource.metadata_only {
        request.list_metadata(&params)?
    } else {
        request.list(&params)?
    };
    // Lists of metadata ask for the list form, every other list for plain JSON; one
    // media type, never a fallback.
    let accept = if resource.metadata_only {
        METADATA_MEDIA_TYPE
    } else {
        JSON_MEDIA_TYPE
    };
    set_accept(&mut built, accept);
    tidy_query(&mut built, false)?;
    Ok(built)
}

/// A watch request: `timeoutSeconds`, bookmarks on, from `resource_version`.
///
/// With `initial_events`, it is a streaming list (`sendInitialEvents=true`,
/// `resourceVersionMatch=NotOlderThan`) without `resourceVersion`: a consistent read,
/// never `resourceVersion=0`.
pub(crate) fn watch(
    collection: &str,
    resource: &ResourceSpec,
    config: &WatchConfig,
    resource_version: Option<&str>,
    initial_events: bool,
) -> Result<ApiRequest, BuildError> {
    let params = WatchParams {
        label_selector: config.label_selector.clone(),
        field_selector: config.field_selector.clone(),
        timeout: Some(config.timeout_seconds),
        bookmarks: true,
        send_initial_events: initial_events,
    };
    let request = Request::new(collection);
    let version = resource_version.unwrap_or("");
    let mut built = if resource.metadata_only {
        request.watch_metadata(&params, version)?
    } else {
        request.watch(&params, version)?
    };
    tidy_query(&mut built, resource_version.is_none())?;
    // A watch streams single objects: the metadata form of a watch is the object form,
    // as kube-core and client-go send it (see the module documentation, "Media types").
    let accept = if resource.metadata_only {
        METADATA_OBJECT_MEDIA_TYPE
    } else {
        JSON_MEDIA_TYPE
    };
    set_accept(&mut built, accept);
    Ok(built)
}

/// A metadata GET of one object.
pub(crate) fn get_metadata(collection: &str, name: &str) -> Result<ApiRequest, BuildError> {
    let mut built = Request::new(collection).get_metadata(name, &GetParams::default())?;
    set_accept(&mut built, METADATA_OBJECT_MEDIA_TYPE);
    Ok(built)
}

/// A full GET of one object (the YAML tab of the detail view, never for a Secret).
pub(crate) fn get_object(collection: &str, name: &str) -> Result<ApiRequest, BuildError> {
    let mut built = Request::new(collection).get(name, &GetParams::default())?;
    set_accept(&mut built, JSON_MEDIA_TYPE);
    Ok(built)
}

/// Sets the single `Accept` value, and drops the `Content-Type` that kube-core adds to
/// metadata requests although they have no body.
fn set_accept(request: &mut ApiRequest, media_type: &'static str) {
    let headers = request.headers_mut();
    headers.insert(header::ACCEPT, HeaderValue::from_static(media_type));
    headers.remove(header::CONTENT_TYPE);
}

/// Removes the empty pairs of the query (kube-core writes `path?&limit=500`) and, with
/// `drop_resource_version`, the `resourceVersion=` that kube-core always appends to a
/// watch, so that a streaming list has no `resourceVersion` at all.
fn tidy_query(request: &mut ApiRequest, drop_resource_version: bool) -> Result<(), BuildError> {
    let uri = request.uri();
    let Some(query) = uri.query() else {
        return Ok(());
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| !(drop_resource_version && pair.starts_with("resourceVersion=")))
        .collect();
    let rebuilt = if kept.is_empty() {
        uri.path().to_string()
    } else {
        format!("{}?{}", uri.path(), kept.join("&"))
    };
    *request.uri_mut() = rebuilt.parse().map_err(|_| BuildError)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(request: &ApiRequest) -> String {
        request.uri().query().unwrap_or_default().to_string()
    }

    #[test]
    fn list_pages_never_send_a_resource_version() {
        let config = WatchConfig::default();
        let first = list_page("/api/v1/pods", &ResourceSpec::pods(), &config, 500, None).unwrap();
        assert_eq!(query(&first), "limit=500");
        assert_eq!(first.headers()[header::ACCEPT], JSON_MEDIA_TYPE);
        let next = list_page(
            "/api/v1/pods",
            &ResourceSpec::pods(),
            &config,
            125,
            Some("token".to_string()),
        )
        .unwrap();
        assert_eq!(query(&next), "limit=125&continue=token");
    }

    #[test]
    fn metadata_lists_ask_for_one_media_type() {
        let config = WatchConfig::default();
        let request = list_page(
            "/api/v1/namespaces/payments/secrets",
            &ResourceSpec::secrets_metadata(),
            &config,
            500,
            None,
        )
        .unwrap();
        let accept: Vec<_> = request.headers().get_all(header::ACCEPT).iter().collect();
        assert_eq!(accept, [METADATA_MEDIA_TYPE]);
        assert!(request.headers().get(header::CONTENT_TYPE).is_none());
    }

    #[test]
    fn streaming_lists_have_no_resource_version() {
        let config = WatchConfig::default();
        let request = watch("/api/v1/pods", &ResourceSpec::pods(), &config, None, true).unwrap();
        assert_eq!(
            query(&request),
            "watch=true&timeoutSeconds=120&allowWatchBookmarks=true&sendInitialEvents=true&resourceVersionMatch=NotOlderThan"
        );
        let resumed = watch(
            "/api/v1/pods",
            &ResourceSpec::pods(),
            &config,
            Some("7"),
            false,
        )
        .unwrap();
        assert_eq!(
            query(&resumed),
            "watch=true&timeoutSeconds=120&allowWatchBookmarks=true&resourceVersion=7"
        );
    }

    #[test]
    fn selectors_are_encoded() {
        let config = WatchConfig {
            field_selector: Some("involvedObject.kind=ExternalSecret".to_string()),
            ..WatchConfig::default()
        };
        let request = list_page(
            "/api/v1/events",
            &ResourceSpec::events(),
            &config,
            500,
            None,
        )
        .unwrap();
        assert_eq!(
            query(&request),
            "fieldSelector=involvedObject.kind%3DExternalSecret&limit=500"
        );
    }
}
