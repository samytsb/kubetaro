//! The discovery documents, as the API server sends them, and their parsing.

use serde::Deserialize;
use thiserror::Error;

use super::DiscoveredResource;

/// A discovery document that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DiscoveryError {
    /// The body is not the JSON of the expected document.
    #[error("discovery document unreadable")]
    Unreadable,
}

// ---------------------------------------------------------------- aggregated (v2)

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireGroupDiscoveryList {
    kind: Option<String>,
    items: Vec<WireGroupDiscovery>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireGroupDiscovery {
    metadata: WireName,
    /// Versions, the preferred one first.
    versions: Vec<WireVersionDiscovery>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireName {
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireVersionDiscovery {
    version: String,
    resources: Vec<WireResourceDiscovery>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireResourceDiscovery {
    resource: String,
    response_kind: Option<WireResponseKind>,
    scope: String,
    verbs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireResponseKind {
    kind: String,
}

/// The resources of an aggregated discovery document (`APIGroupDiscoveryList`, from
/// `/api` or `/apis`), every version of every group, the preferred version of each
/// group first. `Ok(None)` when the body is another document (the server does not
/// serve aggregated discovery: use the legacy documents).
pub fn parse_aggregated(body: &[u8]) -> Result<Option<Vec<DiscoveredResource>>, DiscoveryError> {
    let list: WireGroupDiscoveryList =
        serde_json::from_slice(body).map_err(|_| DiscoveryError::Unreadable)?;
    if list.kind.as_deref() != Some("APIGroupDiscoveryList") {
        return Ok(None);
    }
    let mut resources = Vec::new();
    for group in list.items {
        let group_name = group.metadata.name.unwrap_or_default();
        for version in group.versions {
            for resource in version.resources {
                let Some(kind) = resource.response_kind.map(|kind| kind.kind) else {
                    continue;
                };
                if kind.is_empty() || resource.resource.is_empty() {
                    continue;
                }
                resources.push(DiscoveredResource {
                    group: group_name.clone(),
                    version: version.version.clone(),
                    plural: resource.resource,
                    kind,
                    namespaced: resource.scope == "Namespaced",
                    verbs: resource.verbs,
                });
            }
        }
    }
    Ok(Some(resources))
}

// ---------------------------------------------------------------- legacy

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireGroupList {
    kind: Option<String>,
    groups: Vec<WireGroup>,
    /// `APIVersions` of `/api`: `["v1"]`.
    versions: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WireGroup {
    name: String,
    preferred_version: Option<WireGroupVersion>,
    versions: Vec<WireGroupVersion>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireGroupVersion {
    version: String,
}

/// The groups of a legacy document with their preferred version: `APIGroupList` of
/// `/apis` (`[("apps", "v1"), ...]`), or `APIVersions` of `/api` (`[("", "v1")]`).
pub fn parse_group_list(body: &[u8]) -> Result<Vec<(String, String)>, DiscoveryError> {
    let list: WireGroupList =
        serde_json::from_slice(body).map_err(|_| DiscoveryError::Unreadable)?;
    match list.kind.as_deref() {
        Some("APIVersions") => Ok(list
            .versions
            .first()
            .map(|version| vec![(String::new(), version.clone())])
            .unwrap_or_default()),
        Some("APIGroupList") => Ok(list
            .groups
            .into_iter()
            .filter_map(|group| {
                let version = group
                    .preferred_version
                    .or_else(|| group.versions.into_iter().next())?
                    .version;
                Some((group.name, version))
            })
            .collect()),
        _ => Err(DiscoveryError::Unreadable),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireResourceList {
    resources: Vec<WireApiResource>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireApiResource {
    name: String,
    namespaced: bool,
    kind: String,
    verbs: Vec<String>,
}

/// The resources of one `APIResourceList` (`/api/v1`, `/apis/apps/v1`), subresources
/// (`pods/log`) left out.
pub fn parse_resource_list(
    group: &str,
    version: &str,
    body: &[u8],
) -> Result<Vec<DiscoveredResource>, DiscoveryError> {
    let list: WireResourceList =
        serde_json::from_slice(body).map_err(|_| DiscoveryError::Unreadable)?;
    Ok(list
        .resources
        .into_iter()
        .filter(|resource| !resource.name.contains('/') && !resource.kind.is_empty())
        .map(|resource| DiscoveredResource {
            group: group.to_string(),
            version: version.to_string(),
            plural: resource.name,
            kind: resource.kind,
            namespaced: resource.namespaced,
            verbs: resource.verbs,
        })
        .collect())
}
