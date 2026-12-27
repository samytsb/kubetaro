//! Fixture data of the depth of an Argo CD Application: the shop it deploys, sixteen
//! resources of which four are to look at, and the ten versions Argo CD kept. Every name
//! and address is invented.

use std::sync::Arc;

use kd_api::application::{
    ApplicationDepth, ApplicationRollback, DeployedResource, DeployedVersion, VersionSource,
};
use kd_api::detail::{DetailSummary, DetailView};
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_api::resources::argo::fields;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_shell::palette::{PaletteCell, PaletteEntry, PaletteIndex};

use super::{MINUTE, NOW, resource_detail, summary_field};
use crate::protected::fixture::{application, live_fixture, write_confirmation};
use crate::source::Fixture;

const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The namespace of what the Application deploys.
const NAMESPACE: &str = "shop";

/// The repository of its source.
pub const REPOSITORY: &str = "https://git.example.com/platform/shop.git";

/// The commit in place.
pub const COMMIT: &str = "4f1c2a4b7d9e0f3a5c6b8d1e2f4a6b8c0d2e4f6a";

/// The commit of the versions 11 and 12.
pub const OLD_COMMIT: &str = "9b81c0d4e2aa57f3108cbd4496e0f1a2b3c4d5e6";

/// The kinds of the resources: their Kubernetes name, their group, their plural.
const KINDS: [(&str, &str, &str); 13] = [
    ("Certificate", "cert-manager.io", "certificates"),
    ("ConfigMap", "", "configmaps"),
    ("Deployment", "apps", "deployments"),
    ("ExternalSecret", "external-secrets.io", "externalsecrets"),
    (
        "HorizontalPodAutoscaler",
        "autoscaling",
        "horizontalpodautoscalers",
    ),
    ("Ingress", "networking.k8s.io", "ingresses"),
    ("Namespace", "", "namespaces"),
    ("PodDisruptionBudget", "policy", "poddisruptionbudgets"),
    ("Rollout", "argoproj.io", "rollouts"),
    ("SecretStore", "external-secrets.io", "secretstores"),
    ("Service", "", "services"),
    ("ServiceAccount", "", "serviceaccounts"),
    ("StatefulSet", "apps", "statefulsets"),
];

/// A resource of the shop, with its key: the open cluster serves every kind here.
pub fn resource(kind: &str, name: &str, sync: &str, health: Option<&str>) -> DeployedResource {
    let (_, group, plural) = KINDS
        .into_iter()
        .find(|(known, ..)| *known == kind)
        .expect("a kind of the fixtures");
    let id = Kind::Resource(ResourceId::of(group, plural));
    let namespace = (kind != "Namespace").then(|| NAMESPACE.to_string());
    let key_kind = match kind {
        "ConfigMap" => Kind::ConfigMap,
        "ExternalSecret" => Kind::ExternalSecret,
        "SecretStore" => Kind::SecretStore,
        _ => id,
    };
    DeployedResource {
        kind: kind.to_string(),
        group: group.to_string(),
        namespace: namespace.clone(),
        name: name.to_string(),
        key: Some(ObjectKey {
            kind: key_kind,
            namespace,
            name: name.to_string(),
        }),
        sync: Some(sync.to_string()),
        health: health.map(str::to_string),
        ..DeployedResource::default()
    }
}

/// The sixteen resources, in the order of the host.
fn resources() -> Vec<DeployedResource> {
    let healthy = |kind, name| resource(kind, name, "Synced", Some("Healthy"));
    let plain = |kind, name| resource(kind, name, "Synced", None);
    vec![
        DeployedResource {
            message: Some("Deployment \"shop-api\" exceeded its progress deadline".to_string()),
            ..resource("Deployment", "shop-api", "Synced", Some("Degraded"))
        },
        resource("Service", "shop-cache", "OutOfSync", Some("Missing")),
        DeployedResource {
            dropped: true,
            ..resource("Deployment", "old-exporter", "OutOfSync", Some("Healthy"))
        },
        resource("ConfigMap", "shop-settings", "OutOfSync", None),
        plain("Namespace", "shop"),
        healthy("Ingress", "shop"),
        healthy("HorizontalPodAutoscaler", "shop-api"),
        plain("PodDisruptionBudget", "shop-api"),
        healthy("Service", "shop-api"),
        plain("ServiceAccount", "shop-api"),
        healthy("ExternalSecret", "shop-db"),
        healthy("StatefulSet", "shop-db"),
        healthy("Deployment", "shop-front"),
        healthy("Service", "shop-front"),
        healthy("Certificate", "shop-tls"),
        healthy("SecretStore", "shop-vault"),
    ]
}

/// The version `id`, deployed `ago` before now by `by` (`None`: Argo CD itself).
fn version(id: u64, commit: &str, ago: i64, by: Option<&str>, took: i64) -> DeployedVersion {
    DeployedVersion {
        id,
        sources: vec![VersionSource {
            repository: REPOSITORY.to_string(),
            path: Some("deploy/production".to_string()),
            chart: None,
            target: Some("main".to_string()),
            revision: Some(commit.to_string()),
            settings: Some("Helm".to_string()),
        }],
        deployed_at: NOW - ago,
        took_ms: Some(took * 1_000),
        by: by.map(str::to_string),
        automated: by.is_none(),
        current: id == 14,
    }
}

/// The ten versions, the newest first.
fn versions() -> Vec<DeployedVersion> {
    let commit = |start: &str| format!("{start}57f3108cbd4496e0f1a2b3c4d5e6");
    let marie = Some("marie@example.com");
    vec![
        version(14, COMMIT, 16 * HOUR, None, 41),
        version(13, &commit("c07d9e1b52aa"), 24 * HOUR, None, 38),
        version(12, OLD_COMMIT, 3 * DAY + 2 * HOUR, marie, 134),
        version(11, OLD_COMMIT, 3 * DAY + 2 * HOUR + 7 * MINUTE, marie, 36),
        version(10, &commit("2e6f0a93c1d7"), 5 * DAY, None, 40),
        version(9, &commit("71ab44d0fe38"), 6 * DAY, None, 44),
        version(
            8,
            &commit("e5c2907f6b1d"),
            8 * DAY,
            Some("platform-oncall"),
            52,
        ),
        version(7, &commit("0d3b8a7721ce"), 12 * DAY, None, 39),
        version(6, &commit("b9947ce01f52"), 13 * DAY, None, 128),
        version(5, &commit("5a10fd6e83b4"), 15 * DAY, marie, 47),
    ]
}

/// The shop, on the open cluster, its health written, synced by hand.
pub fn depth() -> ApplicationDepth {
    ApplicationDepth {
        resources: resources(),
        more_resources: 0,
        health_written: true,
        compared_at: Some(NOW - 2 * MINUTE),
        other_cluster: None,
        auto_sync: false,
        versions: versions(),
        more_versions: 0,
        kept: 10,
    }
}

/// The same under Argo CD 3, which does not write the health of each resource.
pub fn depth_without_health() -> ApplicationDepth {
    let mut depth = depth();
    depth.health_written = false;
    for resource in &mut depth.resources {
        resource.health = None;
        resource.message = None;
    }
    // As the host sorts them then: what drifts, then by name.
    depth.resources.sort_by_key(|resource| {
        (
            resource.sync.as_deref() == Some("Synced"),
            resource.name.clone(),
        )
    });
    depth
}

/// The same deployed to another cluster: nothing opens.
pub fn depth_elsewhere() -> ApplicationDepth {
    let mut depth = depth();
    depth.other_cluster = Some("prod-eu-west".to_string());
    for resource in &mut depth.resources {
        resource.key = None;
    }
    depth
}

/// What the app read itself of two of these resources.
pub fn index() -> PaletteIndex {
    let entry = |kind, name: &str, state: &str, severity| {
        PaletteEntry::new(
            ObjectKey::namespaced(kind, NAMESPACE, name),
            state.to_string(),
            severity,
        )
    };
    PaletteIndex {
        revision: 1,
        entries: vec![
            entry(
                Kind::Pod,
                "shop-api-7d9f8c6b5-x2k8q",
                "CrashLoopBackOff",
                Severity::Failing,
            ),
            entry(
                Kind::ExternalSecret,
                "shop-db",
                "SecretSyncedError",
                Severity::Failing,
            ),
            entry(Kind::SecretStore, "shop-vault", "Valid", Severity::Healthy),
        ],
    }
}

/// The detail of the shop with `depth`.
pub fn detail(depth: ApplicationDepth) -> DetailView {
    let lines = [
        (fields::PROJECT, "shop"),
        (fields::DESTINATION, "in-cluster / shop"),
        (fields::SOURCE, "https://git.example.com/platform/shop.git · deploy/production @ main"),
        (fields::SYNC, "OutOfSync"),
        (fields::REVISION, "4f1c2a4b7d9e"),
        (fields::AUTO_SYNC, "manual"),
        (fields::HEALTH, "Degraded"),
        (fields::OPERATION, "Succeeded"),
        (
            fields::RESOURCE,
            "Deployment shop/shop-api · Degraded : Deployment \"shop-api\" exceeded its progress deadline",
        ),
        (fields::MORE_RESOURCES, "3"),
    ]
    .map(|(label, value)| summary_field(label, value));
    let mut view = resource_detail(application(), lines.to_vec(), None);
    if let DetailSummary::Resource(summary) = &mut view.summary {
        summary.kind_name = "Application".to_string();
        summary.api_version = "argoproj.io/v1alpha1".to_string();
        summary.severity = Severity::Failing;
        summary.application = Some(Box::new(depth));
    }
    view
}

/// The live host that holds the detail of the shop with `depth`, and [`index`]. Its cluster
/// serves the Applications.
pub fn fixture(depth: ApplicationDepth) -> Fixture {
    let mut fixture = live_fixture(detail(depth));
    let kind = application().kind;
    if let Kind::Resource(id) = kind {
        fixture.kinds = Arc::new(KindList {
            kinds: vec![ResourceKind {
                id,
                kind,
                name: "Application".to_string(),
                group: "argoproj.io".to_string(),
                version: "v1alpha1".to_string(),
                plural: "applications".to_string(),
                namespaced: true,
                can_list: true,
                can_watch: true,
                category: KindCategory::Custom,
                dedicated_page: false,
            }],
            ..KindList::default()
        });
    }
    fixture.palette = PaletteCell::with_index(index());
    fixture
}

/// The popup of the way back of the shop to the version 12, with or without `prune`;
/// `read`: what the host read of it is there.
pub fn rollback_confirmation(request: u64, prune: bool, read: bool) -> ConfirmationRequest {
    let action = ProtectedAction::RollBackApplication {
        object: application(),
        version: 12,
        prune,
    };
    let mut confirmation = write_confirmation(request, action, "Application", Vec::new());
    let versions = versions();
    if let Some(write) = confirmation.write.as_mut()
        && read
    {
        write.application = Some(Box::new(ApplicationRollback {
            from: versions[0].clone(),
            to: versions[2].clone(),
        }));
    }
    confirmation
}
