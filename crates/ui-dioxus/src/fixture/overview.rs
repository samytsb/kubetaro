//! The overview fixture of the dashboard: synthetic, deterministic data anchored on a
//! clock, consistent with the dashboard mockup (`docs/design/aurore/dashboard.html`):
//! 50 000 Pods on 500 nodes, 312 failing (56 a day ago), 1 284 restarts per hour (310 a
//! day ago), 493 nodes ready, 64 ExternalSecrets with `checkout/db-creds` failing since
//! 14 h 41 min (18:31 with the 09:12 clock of the UI fixtures), its failed syncs in the
//! ESO history, and 3 recent Warning Events.
//!
//! The history is built minute by minute from smooth curves (a degradation 5 hours ago,
//! the ESO failure, a node dip 19 hours ago, an app-closed night 3 days ago), so the
//! three ranges agree with each other. Only kd-api types; the tests and the headless
//! renders put it in a fixture with [`crate::fixture::overview_data`].

use kd_api::charts::EsoSegments;
use kd_api::overview::{
    DeploymentCounts, EndpointCounts, ExternalSecretsOverview, FailingExternalSecret, KindReadings,
    NamespaceCount, NodeCounts, OverviewBucket, OverviewRange, OverviewSeries, OverviewSummary,
    OverviewWarning, PodCounts, PodsOverview, PvcCounts, Reading, SecretsOverview, ServiceCounts,
    WarningsOverview,
};
use kd_api::resources::ResourceId;
use kd_api::{Freshness, Kind, ObjectKey, UnixMillis};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// Total Pods.
const POD_TOTAL: u32 = 50_000;
/// Failing Pods now and a day ago.
const FAILING_NOW: u32 = 312;
const FAILING_DAY_AGO: u32 = 56;
/// Restarts per hour now and a day ago.
const RESTARTS_NOW: u32 = 1_284;
const RESTARTS_DAY_AGO: u32 = 310;
/// Pending and succeeded Pods now.
const PENDING_NOW: u32 = 410;
const SUCCEEDED: u32 = 10;
/// The namespaces with the most failing Pods (namespaces of the fixtures, 293 of the
/// 312 failing Pods).
const FAILING_NAMESPACES: [(&str, u32); 5] = [
    ("checkout", 96),
    ("payments", 71),
    ("analytics", 58),
    ("search", 41),
    ("batch", 27),
];
/// Nodes.
const NODE_TOTAL: u32 = 500;
/// ExternalSecrets.
const EXTERNAL_SECRETS: u32 = 64;
/// Secrets in the namespaces the engine follows (those of the ExternalSecrets), and
/// those an ExternalSecret writes.
const TRACKED_SECRETS: u32 = 158;
const MANAGED_SECRETS: u32 = 61;
/// How long before now `checkout/db-creds` started failing.
const ESO_FAILING_FOR: i64 = 14 * HOUR + 41 * MINUTE;
/// How long before now the Pods started failing more (and restarting).
const DEGRADED_FOR: i64 = 5 * HOUR;
/// How long the degradation took to reach its level.
const RAMP: i64 = 2 * HOUR;

/// The summary and the series of `range` at `now`.
pub fn fixture(now: UnixMillis, range: OverviewRange) -> (OverviewSummary, OverviewSeries) {
    (summary(now), series(now, range))
}

/// The summary at `now`.
fn summary(now: UnixMillis) -> OverviewSummary {
    let failing_since = now - ESO_FAILING_FOR;
    OverviewSummary {
        at: now,
        pods: PodsOverview {
            freshness: Freshness::Live,
            counts: pod_counts(FAILING_NOW, PENDING_NOW),
            restarts_last_hour: RESTARTS_NOW,
            restarts_covered: HOUR,
            failing_day_ago: Some(FAILING_DAY_AGO),
            restarts_day_ago: Some(RESTARTS_DAY_AGO),
            failing_namespaces: FAILING_NAMESPACES
                .iter()
                .map(|(namespace, count)| NamespaceCount {
                    namespace: (*namespace).to_string(),
                    count: *count,
                })
                .collect(),
        },
        kinds: readings(now),
        secrets: SecretsOverview {
            freshness: Freshness::Live,
            total: TRACKED_SECRETS,
            managed: MANAGED_SECRETS,
            refused_namespaces: 0,
        },
        external_secrets: ExternalSecretsOverview {
            freshness: Freshness::Live,
            total: EXTERNAL_SECRETS,
            segments: EsoSegments {
                failing: 1,
                late: 0,
                synced: EXTERNAL_SECRETS - 1,
                unknown: 0,
            },
            failing: vec![FailingExternalSecret {
                key: ObjectKey::namespaced(Kind::ExternalSecret, "checkout", "db-creds"),
                since: Some(whole_minute(failing_since)),
            }],
        },
        warnings: WarningsOverview {
            freshness: Freshness::Live,
            failed: false,
            latest: warnings(now),
        },
        collecting_since: Some(OverviewRange::Week.bucket_starts(now)[0]),
    }
}

/// Pods by status for `failing` failing and `pending` pending Pods.
fn pod_counts(failing: u32, pending: u32) -> PodCounts {
    // 214 / 66 / 32 for 312, the split of the mockup.
    let crash_loop_back_off = failing * 214 / FAILING_NOW;
    let image_pull_back_off = failing * 66 / FAILING_NOW;
    let failed = failing - crash_loop_back_off - image_pull_back_off;
    PodCounts {
        running: POD_TOTAL - failing - pending - SUCCEEDED,
        pending,
        crash_loop_back_off,
        image_pull_back_off,
        failed,
        succeeded: SUCCEEDED,
        other: 0,
    }
}

fn ready<T>(value: T, at: UnixMillis) -> Reading<T> {
    Reading::Ready {
        value,
        at,
        truncated: false,
    }
}

/// The readings of the other kinds, read a few seconds to a few minutes ago.
fn readings(now: UnixMillis) -> KindReadings {
    let claim = |namespace: &str, name: &str| ObjectKey {
        kind: Kind::Resource(ResourceId::of("", "persistentvolumeclaims")),
        namespace: Some(namespace.to_string()),
        name: name.to_string(),
    };
    let top = [
        ("checkout", 64),
        ("payments", 41),
        ("analytics", 23),
        ("search", 12),
        ("batch", 9),
    ];
    KindReadings {
        nodes: ready(
            NodeCounts {
                ready: 493,
                not_ready: 5,
                scheduling_disabled: 2,
                not_ready_nodes: Vec::new(),
            },
            now - 12_000,
        ),
        deployments: ready(
            DeploymentCounts {
                total: 1_846,
                degraded: 31,
                none_available: 0,
                unavailable_replicas: top.iter().map(|(_, count)| count).sum(),
                top_namespaces: top
                    .iter()
                    .map(|(namespace, count)| NamespaceCount {
                        namespace: (*namespace).to_string(),
                        count: *count,
                    })
                    .collect(),
                unavailable: Vec::new(),
            },
            now - 41_000,
        ),
        services: ready(
            ServiceCounts {
                cluster_ip: 204,
                node_port: 14,
                load_balancer: 9,
                external_name: 4,
                other: 0,
            },
            now - 3 * MINUTE,
        ),
        ingresses: ready(18, now - 4 * MINUTE),
        endpoints: ready(
            EndpointCounts {
                ready: 224,
                total: 231,
            },
            now - 2 * MINUTE,
        ),
        config_maps: ready(244, now - 5 * MINUTE),
        persistent_volume_claims: ready(
            PvcCounts {
                bound: 36,
                pending: 2,
                other: 0,
                pending_claims: vec![
                    claim("analytics", "spark-scratch-0"),
                    claim("batch", "export-cache"),
                ],
                deleting: Vec::new(),
            },
            now - 27_000,
        ),
        roles: ready(18, now - 6 * MINUTE),
        cluster_roles: ready(34, now - 7 * MINUTE),
        role_bindings: ready(22, now - 7 * MINUTE),
        cluster_role_bindings: ready(16, now - 7 * MINUTE),
        service_accounts: ready(30, now - 5 * MINUTE),
        ..KindReadings::default()
    }
}

/// The three Warning Events of the mockup, newest first.
fn warnings(now: UnixMillis) -> Vec<OverviewWarning> {
    let warning =
        |ago: i64, reason: &str, kind: &str, namespace: &str, name: &str, count, message: &str| {
            OverviewWarning {
                at: whole_second(now - ago),
                reason: reason.to_string(),
                kind: kind.to_string(),
                namespace: Some(namespace.to_string()),
                name: name.to_string(),
                count,
                message: message.to_string(),
            }
        };
    vec![
        warning(
            MINUTE,
            "BackOff",
            "Pod",
            "checkout",
            "checkout-api-7f9c4d-x2k8q",
            38,
            "Back-off restarting failed container api in pod checkout-api-7f9c4d-x2k8q_checkout(3f1c9a52-6b7e-4d1a-9c2e-8a4b5d6e7f80)",
        ),
        warning(
            3 * MINUTE,
            "SecretSyncedError",
            "ExternalSecret",
            "checkout",
            "db-creds",
            42,
            "could not get secret data from provider: SecretStore vault-prod: permission denied (403)",
        ),
        warning(
            6 * MINUTE,
            "FailedScheduling",
            "Pod",
            "analytics",
            "spark-worker-5d8b9-qm2lp",
            17,
            "0/500 nodes are available: 2 node(s) were unschedulable, 5 node(s) had untolerated taint {node.kubernetes.io/not-ready: }, 493 Insufficient memory. preemption: 0/500 nodes are available: 500 No preemption victims found for incoming pod.",
        ),
    ]
}

// ---------------------------------------------------------------- history

/// The series of `range` at `now`, built minute by minute.
fn series(now: UnixMillis, range: OverviewRange) -> OverviewSeries {
    let open_minute = minute_start(now);
    let bucket_ms = range.bucket_ms();
    let buckets = range
        .bucket_starts(now)
        .into_iter()
        .map(|start| {
            let mut bucket = OverviewBucket {
                start,
                ..OverviewBucket::default()
            };
            let end = (start + bucket_ms).min(open_minute + MINUTE);
            let mut minute = start;
            while minute < end {
                if !app_closed(now, minute) {
                    add_minute(&mut bucket, now, minute, minute == open_minute);
                }
                minute += MINUTE;
            }
            bucket
        })
        .collect();
    OverviewSeries {
        range,
        bucket_ms,
        at: now,
        buckets,
        collecting_since: Some(OverviewRange::Week.bucket_starts(now)[0]),
    }
}

/// The night three days ago when the app was closed (hatched on the week range).
fn app_closed(now: UnixMillis, minute: UnixMillis) -> bool {
    let closed_from = now - 3 * DAY - 2 * HOUR;
    (closed_from..closed_from + 5 * HOUR).contains(&minute)
}

/// Adds one sampled minute to a bucket; the open minute carries the values of now.
fn add_minute(bucket: &mut OverviewBucket, now: UnixMillis, minute: UnixMillis, open: bool) {
    let curves = Curves::at(now, minute);
    bucket.covered += MINUTE;
    bucket.restarts += spread(curves.restarts_per_hour, minute, 1);
    bucket.warnings += spread(curves.warnings_per_hour, minute, 2);
    let failing_eso = minute >= now - ESO_FAILING_FOR;
    bucket.syncs_succeeded += spread(if failing_eso { 63.0 } else { 64.0 }, minute, 3);
    let failed_sync = failing_eso && (minute / MINUTE) % 10 == 0;
    bucket.syncs_failed += u32::from(failed_sync);
    if failing_eso {
        bucket.external_secrets_failing_ms += MINUTE;
    }
    bucket.external_secrets_failing = Some(u32::from(failing_eso));
    let (failing, pending) = if open {
        (FAILING_NOW, PENDING_NOW)
    } else {
        (curves.failing, curves.pending)
    };
    bucket.pods = Some(pod_counts(failing, pending));
    bucket.nodes_ready = Some(if open { 493 } else { curves.nodes_ready });
    bucket.nodes_total = Some(NODE_TOTAL);
    bucket.pvc_pending = Some(curves.pvc_pending);
}

/// The smooth curves of the history at `minute`.
struct Curves {
    failing: u32,
    pending: u32,
    restarts_per_hour: f64,
    warnings_per_hour: f64,
    nodes_ready: u32,
    pvc_pending: u32,
}

impl Curves {
    fn at(now: UnixMillis, minute: UnixMillis) -> Curves {
        let degraded = smoothstep((minute - (now - DEGRADED_FOR)) as f64 / RAMP as f64);
        // A little more activity during the day (UTC), less at night.
        let hour_of_day = (minute.rem_euclid(DAY) / HOUR) as f64;
        let daily = 1.0 + 0.08 * ((hour_of_day - 14.0) / 24.0 * std::f64::consts::TAU).cos();
        let noise = |salt| (unit(minute / (10 * MINUTE), salt) - 0.5) * 2.0;
        let failing_level = f64::from(FAILING_DAY_AGO)
            + f64::from(FAILING_NOW - FAILING_DAY_AGO) * degraded
            + 3.0 * noise(4);
        let restarts = (f64::from(RESTARTS_DAY_AGO)
            + f64::from(RESTARTS_NOW - RESTARTS_DAY_AGO) * degraded)
            * daily
            * (1.0 + 0.04 * noise(5));
        let node_dip = (now - 19 * HOUR..now - 18 * HOUR).contains(&minute);
        let nodes_ready = if minute >= now - 4 * HOUR - 30 * MINUTE {
            493
        } else if node_dip {
            498
        } else {
            NODE_TOTAL
        };
        let pvc_pending = if minute >= now - 40 * MINUTE {
            2
        } else if minute >= now - 3 * HOUR {
            1
        } else {
            0
        };
        Curves {
            failing: failing_level.round().max(0.0) as u32,
            pending: (f64::from(PENDING_NOW) - 6.0 + 8.0 * noise(6)).round() as u32,
            restarts_per_hour: restarts,
            warnings_per_hour: 40.0 + 0.55 * failing_level,
            nodes_ready,
            pvc_pending,
        }
    }
}

/// The share of an hourly rate that falls in `minute`: integers whose mean is the
/// rate divided by 60.
fn spread(per_hour: f64, minute: UnixMillis, salt: u64) -> u32 {
    let per_minute = (per_hour / 60.0).max(0.0);
    (per_minute + unit(minute / MINUTE, salt)).floor() as u32
}

/// 0 below 0, 1 above 1, smooth in between.
fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A deterministic number in [0, 1) for `index` (splitmix64).
fn unit(index: i64, salt: u64) -> f64 {
    let mut z = (index as u64)
        .wrapping_add(salt.wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

fn minute_start(time: UnixMillis) -> UnixMillis {
    time - time.rem_euclid(MINUTE)
}

fn whole_minute(time: UnixMillis) -> UnixMillis {
    minute_start(time)
}

fn whole_second(time: UnixMillis) -> UnixMillis {
    time - time.rem_euclid(1_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 14/11/2026 09:12 UTC, the clock of the UI fixtures.
    const NOW: UnixMillis = 1_794_594_660_000 + (14 * 60 + 41) * MINUTE;

    #[test]
    fn the_summary_is_the_mockup() {
        let summary = summary(NOW);
        assert_eq!(summary.pods.counts.total(), 50_000);
        assert_eq!(summary.pods.counts.failing(), 312);
        assert_eq!(summary.pods.counts.running, 49_268);
        let nodes = summary.kinds.nodes.value().unwrap();
        assert_eq!((nodes.ready, nodes.total()), (493, 500));
        assert_eq!(summary.external_secrets.total, 64);
        let failing = &summary.external_secrets.failing[0];
        assert_eq!(failing.key.name, "db-creds");
        // 13/11 18:31 UTC.
        assert_eq!(failing.since, Some(1_794_594_660_000));
        assert_eq!(summary.warnings.latest.len(), 3);
        let services = summary.kinds.services.value().unwrap();
        assert_eq!(services.total(), 231);
        let claims = summary.kinds.persistent_volume_claims.value().unwrap();
        assert_eq!((claims.total(), claims.pending), (38, 2));
    }

    #[test]
    fn the_ranges_agree_with_the_summary() {
        let hour = series(NOW, OverviewRange::Hour);
        assert_eq!(hour.buckets.len(), 60);
        let last_hour: u32 = hour.buckets.iter().map(|bucket| bucket.restarts).sum();
        assert!((1_200..1_400).contains(&last_hour), "{last_hour}");
        let last = hour.buckets.last().unwrap();
        assert_eq!(last.pods.map(|pods| pods.failing()), Some(312));
        assert_eq!(last.nodes_ready, Some(493));

        let day = series(NOW, OverviewRange::Day);
        assert_eq!(day.buckets.len(), 24);
        let first = day.buckets[0].pods.unwrap().failing();
        assert!((45..70).contains(&first), "{first}");
        // The ESO failure window starts at 18:31: its hour is partly failing.
        let failure_hour = day
            .buckets
            .iter()
            .find(|bucket| bucket.external_secrets_failing_ms > 0)
            .unwrap();
        assert_eq!(failure_hour.external_secrets_failing_ms, 29 * MINUTE);
        assert!(failure_hour.syncs_failed >= 2);
        let total_failed: u32 = day.buckets.iter().map(|bucket| bucket.syncs_failed).sum();
        assert!((80..100).contains(&total_failed), "{total_failed}");

        let week = series(NOW, OverviewRange::Week);
        assert_eq!(week.buckets.len(), 28);
        assert!(
            week.buckets
                .iter()
                .any(|bucket| bucket.covered > 0 && bucket.covered < 6 * HOUR),
            "the closed night shows"
        );
    }
}
