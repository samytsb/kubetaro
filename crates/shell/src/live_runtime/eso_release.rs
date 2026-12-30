//! The release of the ESO controller, for the diagnostic report.
//!
//! One metadata LIST once connected, best effort: the Deployments labelled
//! `app.kubernetes.io/name=external-secrets` (the controller of the official Helm chart;
//! its webhook and cert controller carry other names), cluster-wide, then in the
//! `external-secrets` namespace when the cluster-wide list is refused. The version
//! comes from the `app.kubernetes.io/version` label, else from `helm.sh/chart`
//! (`external-secrets-0.16.2`). Only the labels are read (metadata form, checked before
//! decoding): never a container image, an environment value or a name, and a label is kept
//! only when it is shaped like a version.

use std::collections::{BTreeMap, BTreeSet};

use http::header;
use kd_api::Code;
use kd_api::connection::EsoRelease;
use kd_core::decode_meta::{METADATA_MEDIA_TYPE, check_metadata_response};
use kd_core::live::{ApiTransport, HasCode};

/// The selector of the controller Deployment (URL-encoded
/// `app.kubernetes.io/name=external-secrets`).
const SELECTOR: &str = "labelSelector=app.kubernetes.io%2Fname%3Dexternal-secrets&limit=20";

/// The Deployments of the whole cluster.
const CLUSTER_PATH: &str = "/apis/apps/v1/deployments";

/// The Deployments of the namespace of the Helm chart's documentation.
const NAMESPACE_PATH: &str = "/apis/apps/v1/namespaces/external-secrets/deployments";

/// The largest answer read (20 Deployments in metadata form fit well below).
const MAX_BODY_BYTES: usize = 1024 * 1024;

/// The longest version kept.
const MAX_VERSION_LEN: usize = 40;

/// How a list ended.
enum ListError {
    /// 403.
    Forbidden,
    /// Anything else that gives no list in metadata form.
    Failed(Code),
}

/// Reads the release of the ESO controller.
pub(crate) async fn read_eso_release(transport: &dyn ApiTransport) -> EsoRelease {
    let listed = match list(transport, CLUSTER_PATH).await {
        Err(ListError::Forbidden) => list(transport, NAMESPACE_PATH).await,
        other => other,
    };
    match listed {
        Ok(versions) if versions.is_empty() => EsoRelease::NotFound,
        Ok(versions) => EsoRelease::Versions {
            versions: versions.into_iter().collect(),
        },
        Err(ListError::Forbidden) => EsoRelease::Forbidden,
        Err(ListError::Failed(code)) => {
            tracing::info!(code = %code, "ESO release not read");
            EsoRelease::Failed { code }
        }
    }
}

/// The versions of the controller Deployments listed at `path`.
async fn list(transport: &dyn ApiTransport, path: &str) -> Result<BTreeSet<String>, ListError> {
    let request = http::Request::get(format!("{path}?{SELECTOR}"))
        .header(header::ACCEPT, METADATA_MEDIA_TYPE)
        .body(Vec::new())
        .map_err(|_| ListError::Failed(Code::ReadFailed))?;
    let response = transport
        .send(request)
        .await
        .map_err(|error| ListError::Failed(error.code()))?;
    match response.status().as_u16() {
        200 => {}
        403 => return Err(ListError::Forbidden),
        406 | 415 => return Err(ListError::Failed(Code::WatchMetadataUnsupported)),
        _ => return Err(ListError::Failed(Code::ReadFailed)),
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = response
        .into_body()
        .collect_limited(MAX_BODY_BYTES)
        .await
        .map_err(|error| ListError::Failed(error.code()))?;
    versions_of(&content_type, &body).map_err(ListError::Failed)
}

/// The versions of a `PartialObjectMetadataList` of Deployments.
fn versions_of(content_type: &str, body: &[u8]) -> Result<BTreeSet<String>, Code> {
    #[derive(serde::Deserialize)]
    struct Metadata {
        #[serde(default)]
        labels: BTreeMap<String, String>,
    }
    #[derive(serde::Deserialize)]
    struct Item {
        metadata: Metadata,
    }
    #[derive(serde::Deserialize)]
    struct List {
        kind: Option<String>,
        #[serde(default)]
        items: Vec<Item>,
    }
    let list: List = serde_json::from_slice(body).map_err(|_| Code::ReadFailed)?;
    check_metadata_response(content_type, list.kind.as_deref())?;
    Ok(list
        .items
        .iter()
        .filter_map(|item| release_of(&item.metadata.labels))
        .collect())
}

/// The version of one Deployment from its labels.
fn release_of(labels: &BTreeMap<String, String>) -> Option<String> {
    let from_version = labels
        .get("app.kubernetes.io/version")
        .filter(|value| version_shaped(value));
    let from_chart = || {
        labels
            .get("helm.sh/chart")?
            .strip_prefix("external-secrets-")
            .filter(|value| version_shaped(value))
    };
    from_version
        .map(String::as_str)
        .or_else(from_chart)
        .map(str::to_string)
}

/// Whether `text` looks like a release (`v0.16.2`, `0.10.4`, `v1.0.0-rc.1`): an optional
/// `v`, one to four dot-separated numbers, an optional `-` or `+` suffix of letters,
/// digits, `.` and `-`.
fn version_shaped(text: &str) -> bool {
    let rest = text.strip_prefix('v').unwrap_or(text);
    let (numbers, suffix) = match rest.find(['-', '+']) {
        Some(index) => (&rest[..index], Some(&rest[index + 1..])),
        None => (rest, None),
    };
    let parts: Vec<&str> = numbers.split('.').collect();
    text.len() <= MAX_VERSION_LEN
        && (1..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        && suffix.is_none_or(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        })
}

/// Serves the controller Deployment of `version` (none without a version) on the
/// cluster-wide list of a fake cluster.
#[cfg(any(test, feature = "testkit"))]
pub(crate) fn serve_eso_release(
    server: &kd_core::live::fake::FakeApiServer,
    version: Option<&str>,
) {
    use kd_core::live::fake::{FakeResponse, RouteMatch};
    let items = match version {
        Some(version) => serde_json::json!([{"metadata": {
            "name": "external-secrets", "namespace": "external-secrets",
            "labels": {"app.kubernetes.io/name": "external-secrets",
                "app.kubernetes.io/version": version}}}]),
        None => serde_json::json!([]),
    };
    let body = serde_json::json!({"kind": "PartialObjectMetadataList",
        "apiVersion": "meta.k8s.io/v1", "metadata": {"resourceVersion": "100"}, "items": items});
    server.always(
        RouteMatch::get(CLUSTER_PATH)
            .query("labelSelector", "app.kubernetes.io/name=external-secrets")
            .query("limit", "20"),
        FakeResponse::json(200, &body.to_string()).content_type(METADATA_MEDIA_TYPE),
    );
}

#[cfg(test)]
mod tests {
    use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    use super::*;

    fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn only_version_shaped_labels_are_kept() {
        for good in ["v0.16.2", "0.10.4", "v1", "v1.0.0-rc.1", "1.2.3+build.5"] {
            assert!(version_shaped(good), "{good}");
        }
        for bad in [
            "",
            "v",
            "prod-eu",
            "v1..2",
            "1.2.3.4.5",
            "v1-",
            "1.2/3",
            "v1.2 x",
            "acme-v1",
        ] {
            assert!(!version_shaped(bad), "{bad}");
        }
        assert_eq!(
            release_of(&labels(&[("app.kubernetes.io/version", "v0.16.2")])).as_deref(),
            Some("v0.16.2")
        );
        assert_eq!(
            release_of(&labels(&[
                ("app.kubernetes.io/version", "payments-team"),
                ("helm.sh/chart", "external-secrets-0.10.4"),
            ]))
            .as_deref(),
            Some("0.10.4")
        );
        assert_eq!(
            release_of(&labels(&[("helm.sh/chart", "acme-1.0.0")])),
            None
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_release_comes_from_the_controller_labels() {
        let server = FakeApiServer::new();
        serve_eso_release(&server, Some("v0.16.2"));
        assert_eq!(
            read_eso_release(&server).await,
            EsoRelease::Versions {
                versions: vec!["v0.16.2".to_string()]
            }
        );
        let request = &server.requests()[0];
        assert_eq!(request.accept(), Some(METADATA_MEDIA_TYPE));

        let empty = FakeApiServer::new();
        serve_eso_release(&empty, None);
        assert_eq!(read_eso_release(&empty).await, EsoRelease::NotFound);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_refused_cluster_list_asks_the_chart_namespace() {
        let server = FakeApiServer::new();
        let refused = FakeResponse::kube_status(403, "Forbidden", "deployments is forbidden");
        server.always(RouteMatch::get(CLUSTER_PATH), refused.clone());
        server.always(RouteMatch::get(NAMESPACE_PATH), refused);
        assert_eq!(read_eso_release(&server).await, EsoRelease::Forbidden);
        assert_eq!(server.requests().len(), 2);

        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get(CLUSTER_PATH),
            FakeResponse::kube_status(403, "Forbidden", "deployments is forbidden"),
        );
        let body = r#"{"kind":"PartialObjectMetadataList","apiVersion":"meta.k8s.io/v1","metadata":{},"items":[{"metadata":{"labels":{"helm.sh/chart":"external-secrets-0.10.4"}}}]}"#;
        server.always(
            RouteMatch::get(NAMESPACE_PATH),
            FakeResponse::json(200, body).content_type(METADATA_MEDIA_TYPE),
        );
        assert_eq!(
            read_eso_release(&server).await,
            EsoRelease::Versions {
                versions: vec!["0.10.4".to_string()]
            }
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_full_list_is_never_read() {
        let server = FakeApiServer::new();
        let full = r#"{"kind":"DeploymentList","apiVersion":"apps/v1","items":[{"metadata":{"labels":{"app.kubernetes.io/version":"v0.16.2"}},"spec":{"template":{"spec":{"containers":[{"env":[{"name":"TOKEN","value":"witness"}]}]}}}}]}"#;
        server.always(RouteMatch::get(CLUSTER_PATH), FakeResponse::json(200, full));
        assert_eq!(
            read_eso_release(&server).await,
            EsoRelease::Failed {
                code: Code::WatchMetadataUnsupported
            }
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_list_that_fails_was_not_read() {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get(CLUSTER_PATH), FakeResponse::status(500));
        let code = Code::ReadFailed;
        assert_eq!(read_eso_release(&server).await, EsoRelease::Failed { code });
    }
}
