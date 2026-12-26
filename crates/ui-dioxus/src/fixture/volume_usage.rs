//! Claims of every sort, as a Prometheus would have measured their volumes: nearly full, full of
//! small files, on a disk shared with others, without a number ([`claims`]); and the detail of
//! one of them ([`claim`]), with the curve that gives its forecast ([`curve`]).

use std::sync::Arc;

use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::issues::{Issue, IssueArea, IssueReason, IssueSeverity, VolumeFill};
use kd_api::overview::OverviewRange;
use kd_api::resources::{
    CellValue, KindCategory, RelatedObject, RelationKind, ResourceId, ResourceKind, SummaryField,
};
use kd_api::usage_history::{UsageHistory, VolumePoint, step_ms};
use kd_api::view::{SortColumn, SortDirection, SortSpec};
use kd_api::volume_usage::{
    ClaimVolume, Filled, Forecast, Unmeasured, VolumeLimit, VolumeMeter, VolumeUse, VolumesState,
};
use kd_api::{Kind, ObjectKey};

use super::usage_history::prometheus;
use super::{DAY, HOUR, NOW, detail_ui, group, resource_detail};
use crate::source::Fixture;
use crate::state::UiState;
use crate::usage_history::HistoryData;
use crate::volume_usage::VolumesData;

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

/// What was used of `meter` over `range`, as fast as its forecast says: the days are a little
/// higher than the nights, and what was gained in the last 24 hours fills what is left in the time
/// told.
pub fn curve(meter: &VolumeMeter, range: OverviewRange) -> Vec<VolumePoint> {
    let left = meter.bytes().map_or(0, |bytes| bytes.left()) as f64;
    let an_hour = match meter.forecast {
        Some(Forecast::In {
            hours,
            limit: VolumeLimit::Bytes,
            ..
        }) => left / f64::from(hours),
        _ => 0.0,
    };
    let step = step_ms(range);
    let last = NOW - NOW.rem_euclid(step);
    (0..=range.span_ms() / step)
        .map(|index| last - range.span_ms() + index * step)
        .map(|at| {
            let ago = (NOW - at) as f64 / HOUR as f64;
            let day = (ago / 24.0 * std::f64::consts::TAU).sin() * -0.005;
            let used = (meter.used as f64 - an_hour * ago) * (1.0 + day);
            VolumePoint {
                at,
                used: used.max(0.0) as u64,
            }
        })
        .collect()
}

/// The problem of a claim of [`claims`] nearly full, that one Pod mounts.
pub fn issue(namespace: &str, name: &str) -> Issue {
    let key = claim_key(namespace, name);
    let mut issue = super::issue(
        "PersistentVolumeClaim",
        key,
        IssueReason::VolumeNearlyFull,
        IssueSeverity::NeedsAttention,
        IssueArea::Storage,
        1,
        47,
    );
    issue.since_observed = true;
    let volume = all()
        .into_iter()
        .find(|claim| claim.namespace == namespace && claim.name == name)
        .map(|claim| claim.volume);
    issue.facts.volume = volume
        .as_ref()
        .and_then(VolumeUse::meter)
        .and_then(VolumeMeter::fullest)
        .map(|(limit, filled)| VolumeFill { limit, filled });
    issue
}

/// `page` of a context without a Prometheus.
pub fn without_prometheus(page: (Fixture, UiState)) -> (Fixture, UiState) {
    let (mut fixture, mut ui) = page;
    ui.prometheus = None;
    Arc::make_mut(&mut fixture.kind_view).table.sort = SortSpec::default();
    fixture.data.volumes = None;
    fixture.data.usage_history = None;
    let view = Arc::make_mut(&mut fixture.kind_view);
    for index in 0..view.table.rows.len() {
        if let Some(row) = view.table.rows.get_mut(index) {
            row.volume = None;
        }
    }
    (fixture, ui)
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
    // The fullest first, as they are written here.
    view.table.sort = SortSpec {
        column: SortColumn::Filled,
        direction: SortDirection::Descending,
    };
    for (index, claim) in claims.iter().enumerate() {
        if let Some(row) = view.table.rows.get_mut(index) {
            row.volume = Some(claim.volume);
        }
    }
    let measured = claims.iter().filter(|claim| claim.volume.meter().is_some());
    fixture.data.volumes = Some(VolumesData {
        state: VolumesState::Read {
            at: NOW,
            measured: u32::try_from(measured.count()).unwrap_or(0),
        },
        claim: None,
    });
    let mut ui = group::list_ui(id());
    ui.prometheus = Some(prometheus());
    (fixture, ui)
}

/// The detail of the claim `namespace/name` of [`claims`] over `range`, over its list, mounted by
/// one Pod when it was measured.
pub fn claim(namespace: &str, name: &str, range: OverviewRange) -> (Fixture, UiState) {
    let (mut fixture, mut ui) = claims();
    let key = claim_key(namespace, name);
    let claim = all()
        .into_iter()
        .find(|claim| claim.namespace == namespace && claim.name == name);
    let capacity = claim.as_ref().map_or("", |claim| claim.capacity);
    let volume = claim.as_ref().map(|claim| claim.volume);
    let field = |label: &str, value: &str| SummaryField {
        label: format!("kinds.field.{label}"),
        value: value.to_string(),
    };
    let fields = vec![
        field("volume_phase", "Bound"),
        field("bound_volume", "pvc-11111101-5a7d-4c1e"),
        field("storage_requested", capacity),
        field("storage_capacity", capacity),
        field("access_modes", "ReadWriteOnce"),
        field("storage_class", "gp3"),
        field("volume_mode", "Filesystem"),
    ];
    let mut detail = resource_detail(key.clone(), fields, None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "PersistentVolumeClaim".to_string();
        summary.api_version = "v1".to_string();
        // What was measured is mounted.
        let pod = name.trim_start_matches("data-");
        let mounted = volume.as_ref().and_then(VolumeUse::meter);
        summary.relations = mounted
            .map(|_| RelatedObject {
                relation: RelationKind::Related,
                label: Some("kinds.relation.mounted_by".to_string()),
                kind_name: "Pod".to_string(),
                namespace: Some(namespace.to_string()),
                name: pod.to_string(),
                key: Some(ObjectKey::namespaced(Kind::Pod, namespace, pod)),
            })
            .into_iter()
            .collect();
    }
    fixture.data.detail = Some(Box::new(detail));
    let points = volume
        .as_ref()
        .and_then(VolumeUse::meter)
        .map_or_else(Vec::new, |meter| curve(meter, range));
    fixture.data.usage_history = Some(HistoryData {
        key: key.clone(),
        range,
        read: Some(UsageHistory {
            step: step_ms(range),
            volume: points,
            ..UsageHistory::default()
        }),
        failed: None,
    });
    if let Some(volumes) = fixture.data.volumes.as_mut() {
        volumes.claim = Some(ClaimVolume {
            key: key.clone(),
            volume,
        });
    }
    ui.usage_range = range;
    ui.detail = detail_ui(key, DetailTab::Overview).detail;
    (fixture, ui)
}
