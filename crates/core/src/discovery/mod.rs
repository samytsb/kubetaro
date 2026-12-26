//! Discovery of the kinds a cluster serves, for the generic browser.
//!
//! 1. **Aggregated discovery** (`apidiscovery.k8s.io/v2`, Kubernetes 1.30 and later;
//!    `v2beta1` from 1.26): one GET of `/api` and one of `/apis` with the
//!    `as=APIGroupDiscoveryList` media type give every group, version and resource.
//! 2. **Legacy discovery**, when the server answers the plain forms (`APIVersions`,
//!    `APIGroupList`): `/api/v1`, then `/apis/{group}/{preferred version}` for each
//!    group. A group whose resource list fails (an aggregated APIService that is down)
//!    is skipped: it never breaks the sidebar.
//!
//! When `/api` or `/apis` does not answer, the discovery fails: the caller shows the kinds
//! it knows ([`crate::kinds::builtin_kinds`]) with the code of the failure.
//!
//! Then [`build_kind_list`] keeps the preferred version of each resource, drops the
//! subresources (`pods/log`) and the resources without `list`, and gives each kind its
//! sidebar section ([`crate::kinds::category_of`]).
//!
//! Parsing is pure ([`parse_aggregated`], [`parse_resource_list`], ...) and tested on
//! fixtures; [`discover`] runs the requests over an [`crate::live::ApiTransport`].

mod fetch;
mod wire;

use kd_api::UnixMillis;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};

use crate::kinds::{category_of, engine_kind, has_dedicated_page};

pub use self::fetch::{DISCOVERY_ACCEPT, discover};
pub use self::wire::{DiscoveryError, parse_aggregated, parse_group_list, parse_resource_list};

/// One resource as discovery reports it, in the preferred version of its group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredResource {
    /// API group, `""` for the core group.
    pub group: String,
    /// The version (the preferred one of the group).
    pub version: String,
    /// Plural name (`deployments`); subresources (`pods/log`) are never kept.
    pub plural: String,
    /// Kubernetes kind (`Deployment`).
    pub kind: String,
    /// Whether objects live in a namespace.
    pub namespaced: bool,
    /// Verbs served (`list`, `watch`, `get`...).
    pub verbs: Vec<String>,
}

impl DiscoveredResource {
    /// Whether a verb is served.
    pub fn serves(&self, verb: &str) -> bool {
        self.verbs.iter().any(|served| served == verb)
    }
}

/// The kinds of the sidebar from what discovery found: one entry per (group, plural),
/// in the preferred version only, with `list`; sections in sidebar order, the kinds of
/// the six groups in the order of their files, custom kinds by group then kind.
pub fn build_kind_list(resources: &[DiscoveredResource], now: UnixMillis) -> KindList {
    let mut kinds: Vec<ResourceKind> = Vec::new();
    for resource in resources {
        if resource.plural.contains('/') || !resource.serves("list") {
            continue;
        }
        let Some(category) = category_of(&resource.group, &resource.plural) else {
            continue;
        };
        let id = ResourceId::of(&resource.group, &resource.plural);
        if kinds.iter().any(|known| known.id == id) {
            // A later (less preferred) version of the same resource.
            continue;
        }
        kinds.push(ResourceKind {
            id,
            kind: engine_kind(&resource.group, &resource.plural),
            name: resource.kind.clone(),
            group: resource.group.clone(),
            version: resource.version.clone(),
            plural: resource.plural.clone(),
            namespaced: resource.namespaced,
            can_list: true,
            can_watch: resource.serves("watch"),
            category,
            dedicated_page: has_dedicated_page(&resource.group, &resource.plural),
        });
    }
    // The releases of Helm, read from the Secrets.
    crate::helm::add_releases(&mut kinds);
    kinds.sort_by_key(sidebar_rank);
    KindList {
        kinds,
        discovered_at: Some(now),
        failure: None,
        namespaces: None,
    }
}

/// The sort key of a kind in the sidebar: its section, then its place in its group
/// file (custom kinds: their group, then their name).
fn sidebar_rank(kind: &ResourceKind) -> (KindCategory, usize, String, String) {
    let position = crate::kinds::group_of(&kind.group, &kind.plural)
        .and_then(|enricher| {
            enricher
                .kinds()
                .iter()
                .position(|known| known.group == kind.group && known.plural == kind.plural)
        })
        .unwrap_or(usize::MAX);
    (
        kind.category,
        position,
        kind.group.clone(),
        kind.name.clone(),
    )
}

#[cfg(test)]
mod tests;
