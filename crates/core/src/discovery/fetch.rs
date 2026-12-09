//! The discovery requests over an [`ApiTransport`].

use std::time::Duration;

use bytes::Bytes;
use http::{StatusCode, header};
use kd_api::Code;

use super::DiscoveredResource;
use super::wire::{parse_aggregated, parse_group_list, parse_resource_list};
use crate::live::{ApiTransport, HasCode, code_for_status};

/// The `Accept` of the discovery of `/api` and `/apis`: aggregated discovery v2, then
/// v2beta1, then the legacy documents (what kubectl sends).
pub const DISCOVERY_ACCEPT: &str = "application/json;g=apidiscovery.k8s.io;v=v2;as=APIGroupDiscoveryList,application/json;g=apidiscovery.k8s.io;v=v2beta1;as=APIGroupDiscoveryList,application/json";

/// The largest discovery body read (an aggregated document of a cluster with many CRDs
/// is a few megabytes).
const MAX_DISCOVERY_BYTES: usize = 32 * 1024 * 1024;

/// The deadline of one discovery request, body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Discovers every resource the cluster serves: aggregated discovery when served, else
/// the legacy documents. A legacy group that fails is skipped; only a failure of `/api`
/// itself fails the whole discovery (with its code: `rbac.forbidden`, `watch.error`,
/// a transport code).
pub async fn discover(transport: &dyn ApiTransport) -> Result<Vec<DiscoveredResource>, Code> {
    let core = get(transport, "/api", DISCOVERY_ACCEPT).await?;
    let groups = get(transport, "/apis", DISCOVERY_ACCEPT).await;
    let core_aggregated = parse_aggregated(&core).map_err(|_| Code::WatchError)?;
    let groups_aggregated = match &groups {
        Ok(body) => parse_aggregated(body).ok().flatten(),
        Err(_) => None,
    };
    if let (Some(mut resources), Some(group_resources)) =
        (core_aggregated.clone(), groups_aggregated)
    {
        resources.extend(group_resources);
        return Ok(resources);
    }
    // Legacy discovery: the core group, then each group in its preferred version.
    let mut resources = Vec::new();
    let core_versions = match core_aggregated {
        Some(aggregated) => {
            resources.extend(aggregated);
            Vec::new()
        }
        None => parse_group_list(&core).map_err(|_| Code::WatchError)?,
    };
    let group_versions = match groups {
        Ok(body) => match parse_aggregated(&body) {
            Ok(Some(aggregated)) => {
                resources.extend(aggregated);
                Vec::new()
            }
            _ => parse_group_list(&body).unwrap_or_default(),
        },
        Err(_) => Vec::new(),
    };
    for (group, version) in core_versions.into_iter().chain(group_versions) {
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
}
