//! How full the volumes of the claims are (M19 to M21 and M24): the one request for all of them
//! ([`read_volumes`]), and what it says of a claim ([`VolumesSeen::of`]). And the light one for
//! the volumes nearly full, which are problems ([`read_full_volumes`], I3).
//!
//! The kubelet measures a volume on each Node that mounts it (`kubelet_volume_stats_*`), and
//! exports a field its driver does not give as a **zero**: a raw block device has a capacity and
//! nothing used, nothing free. Such a volume is not measured; it is not empty.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use kd_api::codes::param;
use kd_api::issues::VolumeFill;
use kd_api::resources::{CellValue, ColumnDef, GenericRow, ResourceId};
use kd_api::time::DurationMillis;
use kd_api::usage_history::PrometheusTarget;
use kd_api::volume_usage::{
    Filled, Forecast, NEARLY_FULL_PERMILLE, Unmeasured, VolumeLimit, VolumeMeter, VolumeUse,
};
use kd_api::{Code, Kind, ObjectKey, UnixMillis};
use serde::Deserialize;
use serde_json::Value;

use super::answer::{Curve, points, reason, whole_bytes};
use super::forecast::{HOUR_MS, forecast};
use super::query::{Grid, literal, string};
use super::{READ_DEADLINE, Unreadable, code_of, is_status, range_request, send};
use crate::issues::FullVolume;
use crate::live::ApiTransport;
use crate::model::{State, quantity};

/// The most bytes of an answer: about 1 500 claims, five curves of 25 points each.
pub const MAX_VOLUMES_BYTES: usize = 8 * 1024 * 1024;

const MINUTE_MS: DurationMillis = 60_000;

/// The most namespaces named in the request: for more, all of them are asked for.
const MOST_NAMESPACES: usize = 40;

/// The most bytes a file system that has an end says it has (EFS says 8 EiB, others 1 PiB).
const ENDLESS: u64 = 1 << 50;

/// The gauges asked for, without what they all start with.
const PREFIX: &str = "kubelet_volume_stats_";
const USED: &str = "used_bytes";
const FREE: &str = "available_bytes";
const CAPACITY: &str = "capacity_bytes";
const INODES: &str = "inodes";
const INODES_USED: &str = "inodes_used";

/// The bytes used on the volume of one claim, for its curve (M23). Each Node that mounts it, and
/// each replica of the Prometheus, measured the same volume: the highest, never a sum.
pub(super) fn used_query(namespace: &str, claim: &str) -> String {
    format!(
        "max by (cluster) ({PREFIX}{USED}{{namespace={}, persistentvolumeclaim={}}})",
        string(namespace),
        string(claim)
    )
}

/// How the curves are told apart: the same volume is measured by each Node that mounts it, and by
/// each replica of the Prometheus.
const BY_CLAIM: &str = "max by (__name__, cluster, namespace, persistentvolumeclaim)";

/// The five gauges, of the volumes that `of` picks.
fn gauges(of: &str) -> String {
    let names = [USED, FREE, CAPACITY, INODES, INODES_USED].join("|");
    format!("{{__name__=~\"{PREFIX}({names})\"{of}}}")
}

/// The five gauges of every claim of `namespaces` (empty: all of them).
fn volumes_query(namespaces: &[String]) -> String {
    let of = match namespaces {
        [] => String::new(),
        [one] => format!(", namespace={}", string(one)),
        many => {
            let names: Vec<String> = many.iter().map(|name| literal(name)).collect();
            format!(", namespace=~{}", string(&names.join("|")))
        }
    };
    format!("{BY_CLAIM} ({})", gauges(&of))
}

/// The five gauges of the claims whose volume is nearly full, in every namespace: the Prometheus
/// chooses, so that the answer is a few lines and can be asked for every 10 minutes.
///
/// It gives nothing when it holds several clusters, which the list refuses (M9): the full volume
/// of another cluster would pass for the one of the same name here.
fn full_volumes_query() -> String {
    let nearly = f64::from(NEARLY_FULL_PERMILLE) / 1_000.0;
    format!(
        "{BY_CLAIM} ({} and on (namespace, persistentvolumeclaim) \
         ({PREFIX}{USED} / ({PREFIX}{USED} + {PREFIX}{FREE}) >= {nearly} \
         or {PREFIX}{INODES_USED} / {PREFIX}{INODES} >= {nearly}) \
         and on () (count(count by (cluster) ({PREFIX}{USED})) == 1))",
        gauges("")
    )
}

/// What a Node measured of a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeasuredVolume {
    /// The bytes used.
    pub used: u64,
    /// Used and free together; `None` without an end.
    pub size: Option<u64>,
    /// What the driver says the whole is, the part the file system keeps included.
    pub capacity: u64,
    /// The inodes.
    pub inodes: Option<Filled>,
    /// In how long it is full.
    pub forecast: Option<Forecast>,
}

impl MeasuredVolume {
    /// The numbers as the app tells them.
    fn meter(&self, shared_disk: bool) -> VolumeMeter {
        VolumeMeter {
            used: self.used,
            size: self.size,
            inodes: self.inodes,
            forecast: self.forecast,
            shared_disk,
        }
    }
}

/// What was measured of each volume, by namespace and claim.
pub type Measures = HashMap<(String, String), MeasuredVolume>;

/// The volumes of a group of namespaces at one instant, by namespace and claim.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Volumes {
    /// The time of the numbers.
    pub at: UnixMillis,
    /// The namespaces asked for; empty: all of them.
    pub namespaces: Vec<String>,
    /// The volumes that were measured.
    pub measured: Measures,
}

impl Volumes {
    /// Whether every claim of `namespaces` (empty: all of them) was asked for.
    pub fn covers(&self, namespaces: &[String]) -> bool {
        self.namespaces.is_empty()
            || (!namespaces.is_empty()
                && namespaces.iter().all(|name| self.namespaces.contains(name)))
    }

    /// Whether the Prometheus keeps the measure of no volume at all. Never known when some
    /// namespaces only were asked for: the others may have some.
    pub fn knows_nothing(&self) -> bool {
        self.namespaces.is_empty() && self.measured.is_empty()
    }
}

/// Reads how full the volumes of the claims of `namespaces` (empty: all of them) are now, and
/// over the 24 hours before, with one request to the Prometheus `target`.
pub async fn read_volumes(
    transport: &dyn ApiTransport,
    target: &PrometheusTarget,
    namespaces: &[String],
    now: UnixMillis,
) -> Result<Volumes, Unreadable> {
    let namespaces = if namespaces.len() > MOST_NAMESPACES {
        &[]
    } else {
        namespaces
    };
    // The last point is the present, not the last whole hour.
    let end = whole_minute(now);
    let grid = Grid {
        start: end.saturating_sub(24 * HOUR_MS),
        end,
        step: HOUR_MS,
    };
    let measured = ask(transport, target, &volumes_query(namespaces), grid).await?;
    Ok(Volumes {
        at: end,
        namespaces: namespaces.to_vec(),
        measured,
    })
}

/// Reads which volumes are nearly full now, whatever their namespace, with one light request to
/// the Prometheus `target`. In the order of the namespaces, then of the names.
pub async fn read_full_volumes(
    transport: &dyn ApiTransport,
    target: &PrometheusTarget,
    now: UnixMillis,
) -> Result<Vec<FullVolume>, Unreadable> {
    let end = whole_minute(now);
    let grid = Grid {
        start: end,
        end,
        step: MINUTE_MS,
    };
    let measured = ask(transport, target, &full_volumes_query(), grid).await?;
    let kind = Kind::Resource(ResourceId::of("", "persistentvolumeclaims"));
    let mut full: Vec<FullVolume> = measured
        .into_iter()
        .filter_map(|((namespace, name), volume)| {
            let (limit, filled) = volume.meter(false).fullest()?;
            // Read again here: a driver that gives no free part looks full to the Prometheus.
            (filled.permille() >= NEARLY_FULL_PERMILLE).then(|| FullVolume {
                claim: ObjectKey::namespaced(kind, &namespace, &name),
                fill: VolumeFill { limit, filled },
            })
        })
        .collect();
    full.sort_by(|a, b| a.claim.cmp(&b.claim));
    Ok(full)
}

/// The last whole minute.
fn whole_minute(now: UnixMillis) -> UnixMillis {
    now.div_euclid(MINUTE_MS) * MINUTE_MS
}

/// Asks the Prometheus `target` for the gauges `query` gives over `grid`: what was measured of
/// each volume at its end.
async fn ask(
    transport: &dyn ApiTransport,
    target: &PrometheusTarget,
    query: &str,
    grid: Grid,
) -> Result<Measures, Unreadable> {
    let failed = |code: Code| Unreadable::of(target, code);
    let request =
        range_request(target, query, grid).ok_or_else(|| failed(Code::UsageHistoryNotFound))?;
    let (status, body) = send(transport, request, MAX_VOLUMES_BYTES, READ_DEADLINE, failed).await?;
    match read(&body, grid.end) {
        Answer::Volumes(measured) if status.is_success() => Ok(measured),
        Answer::SeveralClusters if status.is_success() => {
            Err(failed(Code::UsageHistorySeveralClusters))
        }
        Answer::Error(reason) => {
            let mut refused = failed(Code::UsageHistoryQueryFailed);
            if !reason.is_empty() {
                refused.params.insert(param::MESSAGE.to_string(), reason);
            }
            Err(refused)
        }
        _ => Err(failed(code_of(status, is_status(&body)))),
    }
}

/// What one answer says.
#[derive(Debug, Clone, PartialEq)]
enum Answer {
    Volumes(Measures),
    SeveralClusters,
    Error(String),
    Unknown,
}

#[derive(Debug, Deserialize)]
struct WireAnswer {
    status: String,
    #[serde(default)]
    data: Option<WireData>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireData {
    #[serde(rename = "resultType")]
    result_type: String,
    #[serde(default)]
    result: Vec<WireSeries>,
}

#[derive(Debug, Deserialize)]
struct WireSeries {
    #[serde(default)]
    metric: WireMetric,
    /// `[seconds, "value"]`.
    #[serde(default)]
    values: Vec<(f64, String)>,
}

#[derive(Debug, Default, Deserialize)]
struct WireMetric {
    #[serde(default, rename = "__name__")]
    name: String,
    #[serde(default)]
    cluster: String,
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    persistentvolumeclaim: String,
}

/// Reads `body`, whose last instant is `end`.
fn read(body: &[u8], end: UnixMillis) -> Answer {
    let Ok(answer) = serde_json::from_slice::<WireAnswer>(body) else {
        return Answer::Unknown;
    };
    match (answer.status.as_str(), answer.data) {
        ("success", Some(data)) if data.result_type == "matrix" => volumes_of(data.result, end),
        ("error", _) => Answer::Error(reason(answer.error.as_deref().unwrap_or_default())),
        _ => Answer::Unknown,
    }
}

/// The curves of one volume, by gauge.
type Gauges = BTreeMap<&'static str, Curve>;

fn volumes_of(series: Vec<WireSeries>, end: UnixMillis) -> Answer {
    let mut cluster: Option<String> = None;
    let mut volumes: HashMap<(String, String), Gauges> = HashMap::new();
    for WireSeries { metric, values } in series {
        let gauge = [USED, FREE, CAPACITY, INODES, INODES_USED]
            .into_iter()
            .find(|gauge| metric.name.strip_prefix(PREFIX) == Some(*gauge));
        let Some(gauge) = gauge else {
            continue;
        };
        let curve = points(&values);
        if curve.is_empty() || metric.persistentvolumeclaim.is_empty() {
            continue;
        }
        if *cluster.get_or_insert_with(|| metric.cluster.clone()) != metric.cluster {
            return Answer::SeveralClusters;
        }
        volumes
            .entry((metric.namespace, metric.persistentvolumeclaim))
            .or_default()
            .entry(gauge)
            .or_default()
            .extend(curve);
    }
    Answer::Volumes(
        volumes
            .into_iter()
            .filter_map(|(claim, gauges)| Some((claim, measured(&gauges, end)?)))
            .collect(),
    )
}

/// What the gauges of a volume say at `end`; `None` when nothing was measured then, or only
/// how large it is.
fn measured(gauges: &Gauges, end: UnixMillis) -> Option<MeasuredVolume> {
    let now = |gauge: &str| {
        let curve = gauges.get(gauge)?;
        curve.get(&end).map(|value| whole_bytes(*value))
    };
    let used = now(USED)?;
    let free = now(FREE);
    let capacity = now(CAPACITY).unwrap_or(0);
    if used == 0 && free.unwrap_or(0) == 0 {
        return None;
    }
    let size = match free {
        // Nothing free on a volume that is not full: its driver does not say what is. A file
        // system keeps 5 % at the most for itself.
        Some(0) if used < capacity / 10 * 9 => capacity,
        Some(free) => used.saturating_add(free),
        None => capacity,
    };
    let size = (1..ENDLESS).contains(&size).then_some(size);
    let inodes = now(INODES)
        .filter(|total| *total > 0)
        .and_then(|total| Some((now(INODES_USED)?, total)))
        .map(|(used, total)| Filled { used, total });
    let when = |gauge: &str, total: Option<u64>, limit: VolumeLimit| {
        let points: Vec<(UnixMillis, f64)> = gauges
            .get(gauge)?
            .iter()
            .map(|(at, value)| (*at, *value))
            .collect();
        forecast(&points, total? as f64, limit)
    };
    Some(MeasuredVolume {
        used,
        size,
        capacity,
        inodes,
        forecast: sooner(
            when(USED, size, VolumeLimit::Bytes),
            when(
                INODES_USED,
                inodes.map(|inodes| inodes.total),
                VolumeLimit::Inodes,
            ),
        ),
    })
}

/// The one of the two that matters the most: the first to be full, then what cannot be told.
fn sooner(bytes: Option<Forecast>, inodes: Option<Forecast>) -> Option<Forecast> {
    let rank = |forecast: &Forecast| match forecast {
        Forecast::Full { .. } => (0, 0),
        Forecast::In { hours, .. } => (1, *hours),
        Forecast::Uneven => (2, 0),
        Forecast::TooSoon { .. } => (3, 0),
        Forecast::Later => (4, 0),
        Forecast::Steady => (5, 0),
    };
    // The bytes first when they are the same.
    [bytes, inodes].into_iter().flatten().min_by_key(rank)
}

/// What the claim itself says of its volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimFacts {
    /// It has a volume.
    pub bound: bool,
    /// The volume is a raw block device.
    pub block: bool,
    /// The size of the volume, in bytes.
    pub capacity: Option<u64>,
}

impl ClaimFacts {
    /// Nothing is known of the claim.
    pub const UNKNOWN: ClaimFacts = ClaimFacts {
        bound: true,
        block: false,
        capacity: None,
    };

    /// From the row of the list, whose columns are `columns`. A column the server does not give
    /// says nothing against the claim.
    pub fn of_row(row: &GenericRow, columns: &[ColumnDef]) -> ClaimFacts {
        let text = |name: &str| match row.cell_named(columns, name) {
            Some(CellValue::Text(text)) => Some(text.as_str()),
            _ => None,
        };
        ClaimFacts {
            bound: text("Status").is_none_or(|status| status != "Pending"),
            block: text("VolumeMode") == Some("Block"),
            capacity: text("Capacity").and_then(quantity::bytes),
        }
    }

    /// From the object.
    pub fn of_object(object: &Value) -> ClaimFacts {
        let text = |path: &str| object.pointer(path).and_then(Value::as_str);
        ClaimFacts {
            bound: text("/status/phase").is_none_or(|phase| phase != "Pending"),
            block: text("/spec/volumeMode") == Some("Block"),
            capacity: text("/status/capacity/storage").and_then(quantity::bytes),
        }
    }
}

/// The claims that a Pod mounts, as far as the app holds the Pods.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MountedClaims {
    /// The claims a Pod that did not end mounts, by namespace and name.
    claims: HashSet<(String, String)>,
    /// The namespaces whose Pods are held; `None`: every one.
    namespaces: Option<HashSet<String>>,
}

impl MountedClaims {
    /// From the Pods of `state`, held for `namespaces` (`None`: every one).
    pub fn of(state: &State, namespaces: Option<HashSet<String>>) -> MountedClaims {
        let claims = state
            .pods
            .iter()
            .filter(|(_, pod)| !pod.has_ended())
            .flat_map(|(key, pod)| {
                let namespace = key.namespace.clone().unwrap_or_default();
                pod.pvc_claims
                    .iter()
                    .map(move |claim| (namespace.clone(), claim.to_string()))
            })
            .collect();
        MountedClaims { claims, namespaces }
    }

    /// Whether a Pod mounts `claim`; `None` when its Pods are not held.
    fn mounts(&self, claim: &(String, String)) -> Option<bool> {
        self.namespaces
            .as_ref()
            .is_none_or(|held| held.contains(&claim.0))
            .then(|| self.claims.contains(claim))
    }
}

/// What the rows of the claims are filled with: the volumes measured, and the claims that a Pod
/// mounts.
#[derive(Debug, Clone, Default)]
pub struct VolumesSeen {
    /// The volumes; `None` until they were read.
    pub volumes: Option<Arc<Volumes>>,
    /// The claims that are mounted.
    pub mounted: Arc<MountedClaims>,
}

impl VolumesSeen {
    /// What is known of the volume of the claim `key`. `None` while nothing is: it was not read,
    /// or the Prometheus keeps the measure of no volume.
    pub fn of(&self, key: &ObjectKey, facts: ClaimFacts) -> Option<VolumeUse> {
        let volumes = self.volumes.as_ref()?;
        let namespace = key.namespace.clone().unwrap_or_default();
        if volumes.knows_nothing() || !volumes.covers(std::slice::from_ref(&namespace)) {
            return None;
        }
        let claim = (namespace, key.name.clone());
        if let Some(measured) = volumes.measured.get(&claim) {
            // Half as much again: a file system is a little smaller than its claim, and a
            // provisioner rounds a size up.
            let shared_disk = facts
                .capacity
                .is_some_and(|asked| asked > 0 && measured.capacity / 3 > asked / 2);
            return Some(VolumeUse::Measured(measured.meter(shared_disk)));
        }
        let why = match self.mounted.mounts(&claim) {
            _ if !facts.bound => Unmeasured::Unbound,
            _ if facts.block => Unmeasured::Block,
            None => Unmeasured::Unknown,
            Some(false) => Unmeasured::Unmounted,
            Some(true) => Unmeasured::Silent,
        };
        Some(VolumeUse::Unmeasured { why })
    }
}

#[cfg(test)]
mod tests;
