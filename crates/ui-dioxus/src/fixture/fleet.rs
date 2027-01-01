//! The Nodes and the Pods of the Overview for the tests and their headless pages: 1, 6, 40
//! or 500 Nodes with failures and the issues that go with them, calm, refused, seen in part,
//! offline, and empty. Made by the rules of the core ([`kd_api::fleet::plan_of`],
//! [`fill_of`], [`cabinets_of`]), from a fixed sequence of numbers: the same at every run.

use std::path::Path;
use std::sync::Arc;

use kd_api::fleet::{
    FleetNamespace, FleetNode, FleetSnapshot, FleetZone, NodeAllocatable, NodeRequests, NodeSource,
    NodesUnread, PodCoverage, PodTrouble, Unwell, cabinets_of, fill_of, plan_of,
};
use kd_api::issues::{Issue, IssueArea, IssueCounts, IssueList, IssueReason, IssueSeverity};
use kd_api::overview::{
    DeploymentCounts, EndpointCounts, NodeCounts, OverviewBucket, OverviewRange, PodCounts,
    PvcCounts, Reading, ServiceCounts,
};
use kd_api::resources::ResourceId;
use kd_api::{Freshness, Kind, ObjectKey};
use kd_catalog::Catalog;

use super::{MINUTE, NOW};
use crate::source::Fixture;
use crate::state::WindowSize;

/// The Secret that causes the third issue.
pub const SECRET_NAME: &str = "kd-witness-secret";
/// The key its message names.
pub const SECRET_KEY: &str = "kd-witness-key";

/// The epoch of every snapshot.
const EPOCH: u32 = 3;
/// The revision of every snapshot.
const REVISION: u32 = 8;

/// The Pods a Node takes, as Kubernetes has it by default.
const PLACES: u16 = 110;

const ZONES: [&str; 3] = ["eu-west-1a", "eu-west-1b", "eu-west-1c"];

/// The namespaces, each with two workloads: those of the namespace `n` are `2 n` and
/// `2 n + 1`.
const NAMESPACES: [&str; 6] = [
    "ns-storefront",
    "ns-billing",
    "ns-ingest",
    "ns-search",
    "ns-edge",
    "ns-batch",
];

/// The workloads that fail or wait.
const CRASHING: u16 = 0;
const NO_IMAGE: u16 = 2;
const NO_SECRET: u16 = 5;
const NO_NODE: u16 = 11;

/// What the account sees of the cluster.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sight {
    /// All of it, with failures.
    Broken,
    /// All of it, and nothing fails.
    Calm,
    /// Not the Nodes (403).
    Refused,
    /// The Pods of three namespaces.
    Partial,
    /// The cache.
    Offline,
}

/// `nodes` Nodes where Pods fail.
pub fn snapshot(nodes: usize) -> FleetSnapshot {
    build(nodes, Sight::Broken)
}

/// [`snapshot`] with the issues of its Pods, as the list of the host has them.
pub fn with_issues(nodes: usize) -> (FleetSnapshot, Vec<Issue>) {
    (snapshot(nodes), issues_of(nodes))
}

/// Nodes where all is well.
pub fn calm(nodes: usize) -> FleetSnapshot {
    build(nodes, Sight::Calm)
}

/// Nodes that may not be listed: only those that run a visible Pod.
pub fn refused(nodes: usize) -> FleetSnapshot {
    build(nodes, Sight::Refused)
}

/// What an account that reads three namespaces sees.
pub fn partial(nodes: usize) -> FleetSnapshot {
    build(nodes, Sight::Partial)
}

/// What the cache holds.
pub fn offline(nodes: usize) -> FleetSnapshot {
    build(nodes, Sight::Offline)
}

/// A cluster without a Node.
pub fn empty() -> FleetSnapshot {
    FleetSnapshot {
        epoch: EPOCH,
        revision: REVISION,
        source: NodeSource::Read {
            at: NOW,
            truncated: false,
        },
        ..FleetSnapshot::default()
    }
}

/// What an account that may list no Pod sees: `nodes` Nodes, or none when these are refused
/// too.
pub fn unread(nodes: usize) -> FleetSnapshot {
    let mut fleet = if nodes == 0 {
        FleetSnapshot {
            source: NodeSource::SeenByPods {
                why: NodesUnread::Forbidden,
            },
            ..empty()
        }
    } else {
        calm(nodes)
    };
    fleet.coverage = PodCoverage::Namespaces(0);
    fleet.counts = PodCounts::default();
    fleet.namespaces.clear();
    for node in fleet.seats.iter_mut().flatten() {
        let node = Arc::make_mut(node);
        (node.pods, node.failing, node.requested) = (0, 0, None);
        node.namespaces = Default::default();
    }
    fleet
}

/// Puts `fleet` and `issues` in `fixture`, as the host would have sent them.
pub fn furnish(fixture: &mut Fixture, fleet: FleetSnapshot, issues: Vec<Issue>) {
    let critical = issues
        .iter()
        .filter(|issue| issue.severity == IssueSeverity::Critical)
        .count() as u32;
    fixture.data.issues = Some(Box::new(IssueList {
        pods: Freshness::Live,
        counts: IssueCounts {
            critical,
            needs_attention: issues.len() as u32 - critical,
            ..IssueCounts::default()
        },
        open: issues,
        ..IssueList::empty(NOW)
    }));
    fixture.fleet.publish(fleet);
}

/// Gives `fixture` the history and the readings that go with its Nodes, which are there
/// already ([`furnish`]). At every moment of the past at least the Pods that still fail now
/// were failing; an older trouble, which ended, is under them; on the day the app was closed
/// for three hours of the night. The last period has the counts of now.
pub fn remember(fixture: &mut Fixture, range: OverviewRange) {
    let fleet = fixture.fleet.load();
    super::overview_data(&mut fixture.data, NOW, range);
    // The top bar counts the Pods of the list: they are the same.
    Arc::make_mut(&mut fixture.pods).unfiltered_count = fleet.counts.total();
    let nodes: Vec<&FleetNode> = fleet.seats.iter().flatten().map(AsRef::as_ref).collect();
    let known = matches!(fleet.source, NodeSource::Read { .. });
    let total = nodes.len() as u32;
    let offline = matches!(
        fleet.source,
        NodeSource::SeenByPods {
            why: NodesUnread::Offline
        }
    );
    let read_at = if offline { NOW - 120 * MINUTE } else { NOW };
    if let Some(summary) = fixture.data.overview_summary.as_deref_mut() {
        summary.pods.counts = fleet.counts;
        summary.pods.failing_day_ago = Some(fleet.counts.failing() / 5);
        if offline {
            summary.pods.freshness = Freshness::Cache { at: read_at };
        } else if fleet.coverage != PodCoverage::All {
            // The list of the whole cluster stays refused beside those of the namespaces.
            summary.pods.freshness = Freshness::Forbidden { at: NOW };
        }
        let ready = |value: u32| (total * value).div_ceil(500);
        summary.kinds.persistent_volume_claims = Reading::Ready {
            value: PvcCounts {
                bound: 2 + ready(34),
                pending: u32::from(fleet.counts.failing() > 0) * 2,
                ..PvcCounts::default()
            },
            at: read_at,
            truncated: false,
        };
        summary.kinds.services = Reading::Ready {
            value: ServiceCounts {
                cluster_ip: 4 + ready(227),
                ..ServiceCounts::default()
            },
            at: read_at,
            truncated: false,
        };
        summary.kinds.endpoints = Reading::Ready {
            value: EndpointCounts {
                ready: 4 + ready(227) - u32::from(fleet.counts.failing() > 0) * 2,
                total: 4 + ready(227),
            },
            at: read_at,
            truncated: false,
        };
        // One that lacks replicas is an open issue: there is none where nothing is wrong.
        if fleet.counts.failing() == 0
            && let Reading::Ready { value, .. } = &mut summary.kinds.deployments
        {
            *value = DeploymentCounts {
                total: value.total,
                ..DeploymentCounts::default()
            };
        }
        if known {
            let cordoned = |node: &&&FleetNode| node.cordoned && node.ready == Some(true);
            let shut = nodes.iter().filter(cordoned).count() as u32;
            let down = nodes.iter().filter(|node| node.ready != Some(true)).count() as u32;
            summary.kinds.nodes = Reading::Ready {
                value: NodeCounts {
                    ready: total - down - shut,
                    not_ready: down,
                    scheduling_disabled: shut,
                    not_ready_nodes: Vec::new(),
                },
                at: read_at,
                truncated: false,
            };
        } else if offline {
            // The last reading before the start was of this cluster.
            summary.kinds.nodes = Reading::Ready {
                value: NodeCounts {
                    ready: total,
                    ..NodeCounts::default()
                },
                at: read_at,
                truncated: false,
            };
        } else {
            summary.kinds.nodes = Reading::Forbidden { at: NOW };
        }
    }
    let Some(series) = fixture.data.overview_series.as_deref_mut() else {
        return;
    };
    // An old trouble around `middle` minutes ago, `width` minutes wide.
    let wave = |ago: f64, middle: f64, width: f64| (-((ago - middle) / width).powi(2)).exp();
    let failing = f64::from(fleet.counts.failing().max(total / 25 + 1));
    let last = series.buckets.len() - 1;
    for (index, bucket) in series.buckets.iter_mut().enumerate() {
        let end = (bucket.start + series.bucket_ms).min(NOW);
        let ago = ((NOW - end) / MINUTE) as f64;
        let minutes = ((end - bucket.start) / MINUTE) as f64;
        if range == OverviewRange::Day && (200.0..390.0).contains(&ago) {
            *bucket = OverviewBucket {
                start: bucket.start,
                ..OverviewBucket::default()
            };
            continue;
        }
        let calm = fleet.unwell.is_empty();
        let old = |share: f64| (failing * share).round() as u32;
        // Closed for the first half of the period after the night.
        let part = range == OverviewRange::Day && (140.0..200.0).contains(&ago);
        let pods = if index == last {
            fleet.counts
        } else {
            let [mut crash, mut image, mut other, mut pending] = if calm {
                [
                    old(wave(ago, 640.0, 40.0)),
                    0,
                    0,
                    old(0.6 * wave(ago, 900.0, 30.0)),
                ]
            } else {
                [
                    old(0.11 + 0.05 * wave(ago, 760.0, 260.0)),
                    old(0.05 + 0.03 * wave(ago, 560.0, 200.0)),
                    old(0.02),
                    old(0.03 + 0.02 * wave(ago, 420.0, 120.0)),
                ]
            };
            for pod in fleet.unwell.iter() {
                if pod.since.is_none_or(|since| since <= end) {
                    match pod.trouble {
                        PodTrouble::CrashLoop => crash += 1,
                        PodTrouble::ImagePull => image += 1,
                        PodTrouble::OtherFailure => other += 1,
                        PodTrouble::Pending => pending += 1,
                    }
                }
            }
            PodCounts {
                running: (fleet.counts.total()).saturating_sub(crash + image + other + pending),
                pending,
                crash_loop_back_off: crash,
                image_pull_back_off: image,
                failed: other,
                ..PodCounts::default()
            }
        };
        let down = nodes
            .iter()
            .filter(|node| node.cordoned || node.not_ready_since.is_some_and(|since| since <= end))
            .count() as u32;
        let hours = minutes / if part { 120.0 } else { 60.0 };
        bucket.covered = if part {
            series.bucket_ms / 2
        } else {
            (end - bucket.start).max(MINUTE)
        };
        bucket.pods = Some(pods);
        bucket.restarts = (f64::from(pods.failing()) * 4.6 * hours).round() as u32;
        bucket.warnings = (f64::from(pods.failing() + pods.pending) * 4.3 * hours).round() as u32;
        bucket.syncs_succeeded = (64.0 * hours).round() as u32;
        bucket.syncs_failed = if calm || ago > 71.0 {
            0
        } else {
            (22.0 * hours).round() as u32
        };
        bucket.nodes_total = known.then_some(total);
        bucket.nodes_ready = known.then_some(total - down);
    }
}

/// The first issue of `issues` with the chain that explains it, so that the headline has
/// its sentence.
pub fn explained(mut issues: Vec<Issue>) -> Vec<Issue> {
    if let Some(first) = issues.first_mut() {
        first.chain = Some(Box::new(super::s1_pod_chain()));
    }
    issues
}

/// An issue of `reason` on the object `kind` `namespace`/`name`.
pub fn issue(reason: IssueReason, kind: &str, namespace: &str, name: &str) -> Issue {
    let key = match kind {
        "Pod" => ObjectKey::namespaced(Kind::Pod, namespace, name),
        "Secret" => ObjectKey::namespaced(Kind::Secret, namespace, name),
        "SecretStore" => ObjectKey::namespaced(Kind::SecretStore, namespace, name),
        "Node" => ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), name),
        _ => ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("apps", "deployments")),
            namespace,
            name,
        ),
    };
    super::issue(
        kind,
        key,
        reason,
        IssueSeverity::Critical,
        IssueArea::Workloads,
        3,
        0,
    )
}

/// A fixed sequence of numbers between 0 and 1.
struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

fn build(count: usize, sight: Sight) -> FleetSnapshot {
    let mut dice = Dice(count as u32 ^ 0x5EED);
    let plan = plan_of(count);
    let read = matches!(sight, Sight::Broken | Sight::Calm | Sight::Partial);
    let free_known = matches!(sight, Sight::Broken | Sight::Calm);
    // In a large cluster a few Pods in a thousand fail, not one in ten.
    let (crash, image, secret, wait) = if count > 90 {
        (0.13, 0.032, 0.028, 0.9992)
    } else {
        (0.55, 0.30, 0.20, 0.985)
    };

    // The seats: the Nodes of each zone, spread over its cabinets.
    let groups = if read { ZONES.len().min(count) } else { 1 };
    let mut fills = Vec::new();
    let mut per_zone = Vec::new();
    for zone in 0..groups {
        let here = count / groups + usize::from(zone < count % groups);
        let fill = fill_of(plan, here);
        per_zone.push(fill.len() as u16);
        fills.extend(fill);
    }
    let cabinets = cabinets_of(plan, &per_zone);
    let total_seats: usize = cabinets
        .iter()
        .map(|cabinet| usize::from(cabinet.size))
        .sum();
    let mut seats: Vec<Option<Arc<FleetNode>>> = vec![None; total_seats];

    let mut namespaces: Vec<FleetNamespace> = NAMESPACES
        .iter()
        .map(|name| FleetNamespace {
            name: (*name).into(),
            crash: 0,
            image: 0,
            other: 0,
            pending: 0,
            total: 0,
        })
        .collect();
    let mut zones: Vec<FleetZone> = (0..groups)
        .map(|zone| FleetZone {
            name: if read { ZONES[zone].into() } else { "".into() },
            nodes: 0,
            failing: 0,
        })
        .collect();

    let mut counts = PodCounts::default();
    let mut unwell = Vec::new();
    let mut serial = 0_u32;
    let mut index = 0_usize;
    for (cabinet, fill) in cabinets.iter().zip(&fills) {
        for level in 0..*fill {
            let seat = cabinet.first + level;
            let broken = sight != Sight::Calm;
            // One Node is down and one is cordoned, once there are enough of them.
            let down = broken && read && count > 3 && index == count / 2;
            let cordoned = broken && read && count > 5 && index == count / 3;
            let most = 18 + (dice.roll() * 52.0) as u16;
            let (mut pods, mut failing) = (0_u16, 0_u16);
            let mut used = [false; NAMESPACES.len()];
            for _ in 0..most {
                // Not every Node is as full as another.
                if dice.roll() < 0.12 {
                    continue;
                }
                let mut workload = (dice.roll() * 12.0) as u16;
                if sight == Sight::Partial {
                    workload %= 6;
                }
                let luck = dice.roll();
                let trouble = match workload {
                    _ if !broken => None,
                    CRASHING if luck < crash => Some(PodTrouble::CrashLoop),
                    NO_IMAGE if luck < image => Some(PodTrouble::ImagePull),
                    NO_SECRET if luck < secret => Some(PodTrouble::OtherFailure),
                    _ if luck > wait => Some(PodTrouble::Pending),
                    _ => None,
                };
                serial += 1;
                let namespace = workload / 2;
                note(
                    &mut counts,
                    &mut namespaces[usize::from(namespace)],
                    trouble,
                );
                used[usize::from(namespace)] = true;
                pods += 1;
                let Some(trouble) = trouble else {
                    continue;
                };
                failing += u16::from(trouble.is_failing());
                let since = NOW - (3 + (dice.roll() * 160.0) as i64) * MINUTE;
                unwell.push(Unwell {
                    // The start of one Pod in twenty is not known.
                    since: (!serial.is_multiple_of(20)).then_some(since),
                    trouble,
                    namespace,
                    seat: Some(seat),
                });
            }
            let zone = &mut zones[usize::from(cabinet.zone)];
            zone.nodes += 1;
            zone.failing += u32::from(failing);
            seats[usize::from(seat)] = Some(Arc::new(FleetNode {
                name: format!("worker-{:03}", index + 1).into(),
                zone: cabinet.zone,
                ready: read.then_some(!down),
                cordoned,
                not_ready_since: down.then_some(NOW - 11 * MINUTE),
                allocatable: if read {
                    NodeAllocatable {
                        pods: Some(PLACES),
                        cpu_milli: Some(15_890),
                        memory_mib: Some(60_920),
                    }
                } else {
                    NodeAllocatable::default()
                },
                requested: free_known.then(|| NodeRequests {
                    cpu_milli: u32::from(pods) * 170,
                    memory_mib: u32::from(pods) * 640,
                    without_request: pods / 40,
                    pods,
                }),
                pods,
                failing,
                namespaces: (0..)
                    .zip(used)
                    .filter(|(_, used)| *used)
                    .map(|(at, _)| at)
                    .collect(),
            }));
            index += 1;
        }
    }

    // The Pods no Node could take.
    if sight == Sight::Broken {
        for number in 0..9_i64 {
            let namespace = NO_NODE / 2;
            let trouble = PodTrouble::Pending;
            note(
                &mut counts,
                &mut namespaces[usize::from(namespace)],
                Some(trouble),
            );
            unwell.push(Unwell {
                since: Some(NOW - (40 - 4 * number) * MINUTE),
                trouble,
                namespace,
                seat: None,
            });
        }
    }
    // An unknown start comes first.
    unwell.sort_by_key(|pod| pod.since);

    FleetSnapshot {
        epoch: EPOCH,
        revision: REVISION,
        plan,
        source: match sight {
            Sight::Broken | Sight::Calm | Sight::Partial => NodeSource::Read {
                at: NOW - MINUTE,
                truncated: false,
            },
            Sight::Refused => NodeSource::SeenByPods {
                why: NodesUnread::Forbidden,
            },
            Sight::Offline => NodeSource::SeenByPods {
                why: NodesUnread::Offline,
            },
        },
        coverage: if sight == Sight::Partial {
            PodCoverage::Namespaces(3)
        } else {
            PodCoverage::All
        },
        counts,
        zones,
        zoned: read,
        cabinets,
        seats,
        unplaced: 0,
        namespaces,
        unwell: unwell.into(),
    }
}

/// Counts one Pod.
fn note(counts: &mut PodCounts, namespace: &mut FleetNamespace, trouble: Option<PodTrouble>) {
    namespace.total += 1;
    match trouble {
        None => counts.running += 1,
        Some(PodTrouble::Pending) => {
            counts.pending += 1;
            namespace.pending += 1;
        }
        Some(PodTrouble::CrashLoop) => {
            counts.crash_loop_back_off += 1;
            namespace.crash += 1;
        }
        Some(PodTrouble::ImagePull) => {
            counts.image_pull_back_off += 1;
            namespace.image += 1;
        }
        Some(PodTrouble::OtherFailure) => {
            counts.failed += 1;
            namespace.other += 1;
        }
    }
}

/// The open issues of a cluster where Pods fail, in the order of the list.
fn issues_of(count: usize) -> Vec<Issue> {
    let since = |minutes: i64| Some(NOW - minutes * MINUTE);
    let mut crash = issue(
        IssueReason::CrashLoopBackOff,
        "Deployment",
        NAMESPACES[0],
        "checkout-api",
    );
    crash.cause.state = Some("CrashLoopBackOff".to_string());
    crash.since = since(163);
    let mut image = issue(
        IssueReason::ImagePull,
        "Deployment",
        NAMESPACES[1],
        "invoice-renderer",
    );
    image.cause.state = Some("ImagePullBackOff".to_string());
    image.cause.message =
        Some("failed to pull and unpack image: unexpected status: 403 Forbidden".to_string());
    image.since = since(96);
    let mut secret = issue(
        IssueReason::ChainCause,
        "Secret",
        NAMESPACES[2],
        SECRET_NAME,
    );
    secret.cause.message = Some(format!("couldn't find key {SECRET_KEY} in Secret"));
    secret.since = since(71);
    let mut issues = vec![crash, image, secret];
    if count > 3 {
        let mut node = issue(
            IssueReason::NodeNotReady,
            "Node",
            "",
            &format!("worker-{:03}", count / 2 + 1),
        );
        node.cause.state = Some("NotReady".to_string());
        node.since = since(11);
        issues.push(node);
    }
    let mut trainer = issue(
        IssueReason::Unschedulable,
        "Deployment",
        NAMESPACES[5],
        "model-trainer",
    );
    trainer.severity = IssueSeverity::NeedsAttention;
    trainer.cause.state = Some("Unschedulable".to_string());
    trainer.cause.message = Some("0/500 nodes are available: 500 Insufficient cpu.".to_string());
    trainer.since = since(40);
    issues.push(trainer);
    issues
}

/// Writes the page of a headless render when `KD_DIOXUS_DUMP_DIR` is set: `<name>.html`, a
/// still that a browser opens without the app. It has no script: the header is its ground.
pub fn dump_page(name: &str, html: &str, catalog: &Catalog) {
    let window = WindowSize {
        width: 1440.0,
        height: 900.0,
    };
    dump_page_at(name, html, catalog, window);
}

/// [`dump_page`] in a window of another size: the one the state of the page was given.
pub fn dump_page_at(name: &str, html: &str, catalog: &Catalog, window: WindowSize) {
    let Ok(dir) = std::env::var("KD_DIOXUS_DUMP_DIR") else {
        return;
    };
    let dir = Path::new(&dir);
    // The fonts, from the source tree in place of the protocol of the app.
    let fonts = format!("file://{}/", kd_tokens::fonts::fonts_dir().display());
    let served = format!("{}{}", crate::page::ASSET_ORIGIN, crate::page::FONTS_PREFIX);
    let mut css = crate::page::stylesheet(None, &kd_tokens::font_plan()).replace(&served, &fonts);
    let WindowSize { width, height } = window;
    css.push_str(&format!(
        ".app {{ width: {width}px; height: {height}px; }}\n"
    ));
    // It shows the end state of the opening movements.
    css.push_str("*, *::before { animation: none !important; }\n");
    let language = catalog.locale().code();
    let page = format!(
        "<!DOCTYPE html><html lang=\"{language}\"><head><meta charset=\"utf-8\"><style>{css}</style></head>\
<body><div id=\"main\">{html}</div></body></html>"
    );
    std::fs::write(dir.join(format!("{name}.html")), page).expect("the page is written");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_figures_of_a_fixture_agree() {
        for nodes in [1, 6, 40, 500, 620] {
            let (fleet, issues) = with_issues(nodes);
            assert_eq!(fleet.seats.iter().flatten().count(), nodes);
            assert_eq!(fleet.plan, plan_of(nodes));
            let waiting = fleet.unwell.iter().filter(|pod| pod.seat.is_none()).count() as u32;
            let on_nodes = fleet.seats.iter().flatten();
            let pods: u32 = on_nodes.map(|node| u32::from(node.pods)).sum();
            assert_eq!(pods + waiting, fleet.counts.total());
            let failing: u32 = fleet.zones.iter().map(|zone| zone.failing).sum();
            assert_eq!(failing, fleet.counts.failing());
            assert_eq!(
                fleet.unwell.len() as u32,
                fleet.counts.failing() + fleet.counts.pending
            );
            assert!(issues.len() >= 4);
        }
        assert!(calm(40).unwell.is_empty());
        assert!(!refused(40).zoned && offline(40).node(0).is_some());
        assert_eq!(partial(40).coverage, PodCoverage::Namespaces(3));
        assert!(empty().epoch != 0 && empty().seats.is_empty());
    }
}
