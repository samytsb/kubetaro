//! Claims of every sort, as a Prometheus would have measured their volumes: nearly full, full of
//! small files, on a disk shared with others, without a number ([`claims`]); and the detail of
//! one of them ([`claim`]).

use std::sync::Arc;

use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::resources::{
    CellValue, KindCategory, RelatedObject, RelationKind, ResourceId, ResourceKind, SummaryField,
};
use kd_api::volume_usage::{Filled, Forecast, Unmeasured, VolumeLimit, VolumeMeter, VolumeUse};
use kd_api::{Kind, ObjectKey};

use super::{DAY, detail_ui, group, resource_detail};
use crate::source::Fixture;
use crate::state::UiState;

/// A gibibyte.
const GI: u64 = 1 << 30;

/// A claim of [`claims`].
struct Claim {
    namespace: &'static str,
    name: &'static str,
    status: &'static str,
    capacity: &'static str,
    modes: &'static str,
    class: &'static str,
    days: i64,
    volume: VolumeUse,
}

/// `used` tenths of a gibibyte of `size` gibibytes.
fn measured(used: u64, size: u64, forecast: Forecast) -> VolumeMeter {
    VolumeMeter {
        used: used * GI / 10,
        size: Some(size * GI),
        inodes: Some(Filled {
            used: used * 900,
            total: size * 65_536,
        }),
        forecast: Some(forecast),
        shared_disk: false,
    }
}

fn full_in(hours: u32, limit: VolumeLimit) -> Forecast {
    Forecast::In {
        hours,
        limit,
        since: None,
    }
}

/// The claims, the fullest first.
fn all() -> Vec<Claim> {
    let claim = |namespace, name, capacity, class, days, volume| Claim {
        namespace,
        name,
        status: "Bound",
        capacity,
        modes: "RWO",
        class,
        days,
        volume,
    };
    let known = VolumeUse::Measured;
    let unknown = |why| VolumeUse::Unmeasured { why };
    let bytes = |hours| full_in(hours, VolumeLimit::Bytes);
    let uploads = VolumeMeter {
        inodes: Some(Filled {
            used: 1_192_000,
            total: 1_310_720,
        }),
        ..measured(74, 20, full_in(31, VolumeLimit::Inodes))
    };
    let shared = VolumeMeter {
        shared_disk: true,
        ..measured(6_120, 985, Forecast::Later)
    };
    vec![
        claim(
            "payments",
            "data-postgres-0",
            "100Gi",
            "gp3",
            412,
            known(measured(942, 100, bytes(72))),
        ),
        claim("web", "uploads", "20Gi", "gp3", 230, known(uploads)),
        claim(
            "monitoring",
            "prometheus-k8s-db-0",
            "50Gi",
            "gp3",
            188,
            known(measured(409, 50, bytes(290))),
        ),
        claim(
            "search",
            "data-opensearch-0",
            "200Gi",
            "io2",
            96,
            known(measured(1_384, 200, Forecast::Uneven)),
        ),
        claim(
            "search",
            "data-opensearch-1",
            "200Gi",
            "io2",
            96,
            known(measured(1_290, 200, Forecast::Later)),
        ),
        Claim {
            modes: "RWX",
            ..claim(
                "tools",
                "shared-files",
                "10Gi",
                "nfs-client",
                540,
                known(shared),
            )
        },
        claim(
            "ingest",
            "data-kafka-0",
            "500Gi",
            "gp3",
            61,
            known(measured(2_110, 500, Forecast::Steady)),
        ),
        claim(
            "cache",
            "redis-data-0",
            "8Gi",
            "gp3",
            33,
            known(measured(9, 8, Forecast::Steady)),
        ),
        claim(
            "batch",
            "backup-2026-11",
            "40Gi",
            "gp3",
            38,
            unknown(Unmeasured::Unmounted),
        ),
        claim(
            "dev",
            "scratch",
            "5Gi",
            "hostpath",
            12,
            unknown(Unmeasured::Silent),
        ),
        Claim {
            status: "Pending",
            capacity: "",
            modes: "",
            ..claim(
                "dev",
                "new-index",
                "",
                "gp3",
                0,
                unknown(Unmeasured::Unbound),
            )
        },
    ]
}

fn id() -> ResourceId {
    ResourceId::of("", "persistentvolumeclaims")
}

/// The key of a claim.
pub fn claim_key(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(id()), namespace, name)
}

/// The list of the claims, with their numbers.
pub fn claims() -> (Fixture, UiState) {
    let claims = all();
    let rows = claims
        .iter()
        .map(|claim| {
            let bound = claim.status == "Bound";
            let volume = format!("pvc-{:08x}-5a7d-4c1e", claim.name.len() * 0x0123_4567);
            let cells = [
                claim.status,
                if bound { &volume } else { "" },
                claim.capacity,
                claim.modes,
                claim.class,
            ];
            let cells = cells.map(|cell| CellValue::Text(cell.to_string())).to_vec();
            (
                claim_key(claim.namespace, claim.name),
                cells,
                claim.days * DAY,
            )
        })
        .collect();
    let columns = [
        "Status",
        "Volume",
        "Capacity",
        "Access Modes",
        "StorageClass",
    ];
    let mut fixture = group::list(id(), &columns, rows, 0);
    let mut kinds = (*fixture.kinds).clone();
    kinds.kinds.push(ResourceKind {
        id: id(),
        kind: Kind::Resource(id()),
        name: "PersistentVolumeClaim".to_string(),
        group: String::new(),
        version: "v1".to_string(),
        plural: "persistentvolumeclaims".to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Storage,
        dedicated_page: false,
    });
    fixture.kinds = Arc::new(kinds);
    let view = Arc::make_mut(&mut fixture.kind_view);
    for (index, claim) in claims.iter().enumerate() {
        if let Some(row) = view.table.rows.get_mut(index) {
            row.volume = Some(claim.volume);
        }
    }
    (fixture, group::list_ui(id()))
}

/// The detail of the claim `namespace/name` of [`claims`], over its list, mounted by one Pod.
pub fn claim(namespace: &str, name: &str) -> (Fixture, UiState) {
    let (mut fixture, mut ui) = claims();
    let key = claim_key(namespace, name);
    let field = |label: &str, value: &str| SummaryField {
        label: format!("kinds.field.{label}"),
        value: value.to_string(),
    };
    let fields = vec![
        field("volume_phase", "Bound"),
        field("bound_volume", "pvc-11111101-5a7d-4c1e"),
        field("storage_requested", "100Gi"),
        field("storage_capacity", "100Gi"),
        field("access_modes", "ReadWriteOnce"),
        field("storage_class", "gp3"),
        field("volume_mode", "Filesystem"),
    ];
    let mut detail = resource_detail(key.clone(), fields, None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "PersistentVolumeClaim".to_string();
        summary.api_version = "v1".to_string();
        summary.relations = vec![RelatedObject {
            relation: RelationKind::Related,
            label: Some("kinds.relation.mounted_by".to_string()),
            kind_name: "Pod".to_string(),
            namespace: Some(namespace.to_string()),
            name: "postgres-0".to_string(),
            key: Some(ObjectKey::namespaced(Kind::Pod, namespace, "postgres-0")),
        }];
    }
    fixture.data.detail = Some(Box::new(detail));
    ui.detail = detail_ui(key, DetailTab::Overview).detail;
    (fixture, ui)
}
