//! The versions a cluster serves the kinds of the Gateway API in.

use kd_api::reach::{gateway_classes, gateways, http_routes, reference_grants};
use kd_api::resources::{KindList, ResourceId};

/// The version each kind of the Gateway API is asked in. They are custom resources: an older
/// release of the API serves an older version only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayVersions {
    pub(super) routes: String,
    pub(super) gateways: String,
    pub(super) classes: String,
    pub(super) grants: String,
}

impl GatewayVersions {
    /// The versions `kinds`, what the cluster said it serves; for a kind it does not list,
    /// the version every recent release has.
    pub fn served(kinds: &KindList) -> GatewayVersions {
        let version = |id: ResourceId, usual: &str| {
            let served = kinds.get(id).map(|kind| kind.version.clone());
            served.unwrap_or_else(|| usual.to_string())
        };
        GatewayVersions {
            routes: version(http_routes(), "v1"),
            gateways: version(gateways(), "v1"),
            classes: version(gateway_classes(), "v1"),
            // The one kind that became `v1` later than the others.
            grants: version(reference_grants(), "v1beta1"),
        }
    }
}

impl Default for GatewayVersions {
    fn default() -> Self {
        GatewayVersions::served(&KindList::default())
    }
}
