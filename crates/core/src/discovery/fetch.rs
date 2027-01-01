//! The discovery requests over an [`ApiTransport`].

use std::time::Duration;

use bytes::Bytes;
use http::{StatusCode, header};
use kd_api::Code;

use super::DiscoveredResource;
use super::wire::{parse_aggregated, parse_group_list, parse_resource_list};
use crate::live::{ApiTransport, HasCode, asked_again, code_for_status};

/// The `Accept` of the discovery of `/api` and `/apis`: aggregated discovery v2, then
/// v2beta1, then the legacy documents (what kubectl sends).
pub const DISCOVERY_ACCEPT: &str = "application/json;g=apidiscovery.k8s.io;v=v2;as=APIGroupDiscoveryList,application/json;g=apidiscovery.k8s.io;v=v2beta1;as=APIGroupDiscoveryList,application/json";

/// The largest discovery body read (an aggregated document of a cluster with many CRDs
/// is a few megabytes).
const MAX_DISCOVERY_BYTES: usize = 32 * 1024 * 1024;

/// The deadline of one discovery request, body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Discovers every resource the cluster serves: aggregated discovery when served, else
/// the legacy documents. A legacy group that fails is skipped; a failure of `/api` or of
/// `/apis` fails the whole discovery (with its code: `rbac.forbidden`, `watch.error`, a
/// transport code: the host asks again), as half an answer would read as kinds the cluster does
/// not serve.
pub async fn discover(transport: &dyn ApiTransport) -> Result<Vec<DiscoveredResource>, Code> {
    let mut resources = Vec::new();
    // Legacy discovery: the core group, then each group in its preferred version.
    let mut versions = Vec::new();
    for root in ["/api", "/apis"] {
        let body = get(transport, root, DISCOVERY_ACCEPT).await?;
        match parse_aggregated(&body).map_err(|_| Code::WatchError)? {
            Some(aggregated) => resources.extend(aggregated),
            None => versions.extend(parse_group_list(&body).map_err(|_| Code::WatchError)?),
        }
    }
    for (group, version) in versions {
        let path = if group.is_empty() {
            format!("/api/{version}")
        } else {
            format!("/apis/{group}/{version}")
        };
        let Ok(body) = get(transport, &path, "application/json").await else {
            // An aggregated API that is down must not break the sidebar.
            continue;
        };
        if let Ok(found) = parse_resource_list(&group, &version, &body) {
            resources.extend(found);
        }
    }
    Ok(resources)
}

/// One GET with its deadline; the body of a success.
async fn get(
    transport: &dyn ApiTransport,
    path: &str,
    accept: &'static str,
) -> Result<Bytes, Code> {
    let request = http::Request::get(path)
        .header(header::ACCEPT, accept)
        .body(Vec::new())
        .map_err(|_| Code::WatchError)?;
    let exchange = async {
        let response = transport
            .send(request)
            .await
            .map_err(|error| error.code())?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Err(Code::WatchError);
        }
        if let Some(code) = code_for_status(status) {
            return Err(code);
        }
        response
            .into_body()
            .collect_limited(MAX_DISCOVERY_BYTES)
            .await
            .map_err(|error| error.code())
    };
    tokio::time::timeout(REQUEST_TIMEOUT, exchange)
        .await
        .unwrap_or(Err(Code::WatchUnreachable))
        .map_err(asked_again)
}
