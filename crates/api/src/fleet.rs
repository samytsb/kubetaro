//! The Nodes and the Pods of the Overview at one instant, counted: the seats of the
//! cabinets, what each Node holds, the namespaces, and the Pods that fail or wait. Plain
//! data for the UI: it is never stored, never sent to a server, never given to the
//! assistant, so there is no serde. Names are the raw ones of the cluster. Whoever paints
//! one calls `display_safe`.
//!
//! The core keeps the seats and publishes a [`FleetSnapshot`] into a [`FleetCell`]. The
//! headline, the charts and the cabinets all read that one snapshot, so they never
//! disagree. It names Nodes, zones and namespaces only: no Pod, no owner and no Secret.
//!
//! The places of the cabinets ([`plan_of`], [`fill_of`], [`cabinets_of`]) are pure
//! functions of this package, because the core and the fixtures of the UI both need them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use arc_swap::ArcSwap;

use crate::codes::Code;
use crate::overview::PodCounts;
use crate::time::{DurationMillis, UnixMillis};

/// Shortest time between two snapshots.
pub const FLEET_INTERVAL_MS: DurationMillis = 1_000;

/// Most Nodes with a cell in the cabinets; above it the plan is [`FleetPlan::Flat`].
pub const FLEET_MAX_NODES: usize = 500;

/// Where a Node stands: an index in [`FleetSnapshot::seats`]. It never moves while
/// [`FleetSnapshot::epoch`] stays.
pub type Seat = u16;

/// The state of a Pod that is not well, as the counters class it ([`PodCounts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PodTrouble {
    /// Phase `Pending`, not failing.
    Pending,
    /// `CrashLoopBackOff`.
    CrashLoop,
    /// `ImagePullBackOff` or `ErrImagePull`.
    ImagePull,
    /// Any other failure.
    OtherFailure,
}

impl PodTrouble {
    /// Whether the counters call the Pod failing ([`PodCounts::failing`]). One that is not
    /// waits.
    pub fn is_failing(self) -> bool {
        self != PodTrouble::Pending
    }
}

/// A Node and the counts of its Pods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetNode {
    /// The Node.
    pub name: Arc<str>,
    /// Index in [`FleetSnapshot::zones`].
    pub zone: u16,
    /// Its `Ready` state; `None` when it is only seen through its Pods.
    pub ready: Option<bool>,
    /// `SchedulingDisabled`.
    pub cordoned: bool,
    /// When this app saw it stop being ready; `None` if it was so at the first reading.
    pub not_ready_since: Option<UnixMillis>,
    /// What it offers.
    pub allocatable: NodeAllocatable,
    /// What its Pods ask for; `None` when it is not known.
    pub requested: Option<NodeRequests>,
    /// Its Pods; Succeeded ones do not count.
    pub pods: u16,
    /// Its failing Pods.
    pub failing: u16,
    /// The namespaces of its Pods, sorted: indexes in [`FleetSnapshot::namespaces`].
    pub namespaces: Arc<[u16]>,
}

/// What a Node offers to Pods. Each number is `None` when the Node was not read or its
/// text was not understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NodeAllocatable {
    /// Pods.
    pub pods: Option<u16>,
    /// Thousandths of a core.
    pub cpu_milli: Option<u32>,
    /// MiB of memory.
    pub memory_mib: Option<u32>,
}

/// What the Pods of a Node ask for, as the scheduler adds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NodeRequests {
    /// Thousandths of a core.
    pub cpu_milli: u32,
    /// MiB of memory.
    pub memory_mib: u32,
    /// Pods that ask for nothing.
    pub without_request: u16,
    /// Pods that hold a place: one that ended holds none.
    pub pods: u16,
}

/// A cabinet: the seats `first..first + size`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cabinet {
    /// Index in [`FleetSnapshot::zones`].
    pub zone: u16,
    /// Its first seat.
    pub first: Seat,
    /// Its number of seats.
    pub size: u16,
}

/// The size of the cabinets, chosen when the seats are given and kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FleetPlan {
    /// Up to 12 Nodes.
    #[default]
    Small,
    /// 13 to 90.
    Medium,
    /// 91 to [`FLEET_MAX_NODES`].
    Large,
    /// More: the cabinets are not drawn.
    Flat,
}

/// Where the Nodes come from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NodeSource {
    /// Not answered yet: there is nothing to draw, the epoch is 0.
    #[default]
    Waiting,
    /// The Nodes reading.
    Read {
        /// When.
        at: UnixMillis,
        /// The list was cut: there are more Nodes.
        truncated: bool,
    },
    /// Only the Nodes the visible Pods run on.
    SeenByPods {
        /// Why the Nodes themselves are not read.
        why: NodesUnread,
    },
}

/// Why the Nodes are not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodesUnread {
    /// 403.
    Forbidden,
    /// Another failure.
    Failed(Code),
    /// No connection: the Pods are those of the cache.
    Offline,
}

/// Which Pods the app sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PodCoverage {
    /// Those of every namespace.
    #[default]
    All,
    /// Those of so many namespaces.
    Namespaces(u32),
}

/// A zone and its numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetZone {
    /// The label of its Nodes; empty: the Nodes without a zone.
    pub name: Arc<str>,
    /// Its Nodes.
    pub nodes: u32,
    /// The failing Pods of its Nodes.
    pub failing: u32,
}

/// A namespace and its Pods, with or without a Node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetNamespace {
    /// The namespace; empty: a free slot.
    pub name: Arc<str>,
    /// Pods in `CrashLoopBackOff`.
    pub crash: u32,
    /// Pods that cannot pull an image.
    pub image: u32,
    /// Pods with another failure.
    pub other: u32,
    /// Pending Pods.
    pub pending: u32,
    /// All its Pods but the Succeeded ones.
    pub total: u32,
}

/// A Pod that fails or waits, wherever it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unwell {
    /// The start of the failure or of the wait; `None`: not known, so before any moment.
    pub since: Option<UnixMillis>,
    /// Its state.
    pub trouble: PodTrouble,
    /// Index in [`FleetSnapshot::namespaces`].
    pub namespace: u16,
    /// Its Node, when it has one with a seat.
    pub seat: Option<Seat>,
}

/// The Nodes and the Pods at one instant.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FleetSnapshot {
    /// Unique in the process; 0: nothing to draw yet. Seats and indexes hold while it
    /// stays.
    pub epoch: u32,
    /// Grows by one at each publication, never goes back inside an epoch.
    pub revision: u32,
    /// The size of the cabinets.
    pub plan: FleetPlan,
    /// Where the Nodes come from.
    pub source: NodeSource,
    /// Which Pods are seen.
    pub coverage: PodCoverage,
    /// The Pods by status, read at the same instant as the seats.
    pub counts: PodCounts,
    /// The zones, by name; the Nodes without one come first.
    pub zones: Vec<FleetZone>,
    /// Whether a Node has a zone; `false`: one group, no name.
    pub zoned: bool,
    /// The cabinets, zone by zone.
    pub cabinets: Vec<Cabinet>,
    /// The Nodes by seat; `None`: a blank panel.
    pub seats: Vec<Option<Arc<FleetNode>>>,
    /// Nodes without a seat yet: their zone is not read, or their cabinet not added.
    pub unplaced: u32,
    /// The namespaces of the Pods.
    pub namespaces: Vec<FleetNamespace>,
    /// The Pods that fail or wait, by start, unknown first.
    pub unwell: Arc<[Unwell]>,
}

impl FleetSnapshot {
    /// The Node at `seat`.
    pub fn node(&self, seat: Seat) -> Option<&FleetNode> {
        self.seats.get(usize::from(seat))?.as_deref()
    }

    /// The Pods that already failed or waited at `end` and still do. A prefix of
    /// [`FleetSnapshot::unwell`]: an unknown start counts.
    pub fn unwell_at(&self, end: UnixMillis) -> &[Unwell] {
        let count = self
            .unwell
            .partition_point(|pod| pod.since.is_none_or(|since| since <= end));
        &self.unwell[..count]
    }
}

// ------------------------------------------------------------------ places

/// The plan of so many Nodes.
pub fn plan_of(nodes: usize) -> FleetPlan {
    match nodes {
        0..=12 => FleetPlan::Small,
        13..=90 => FleetPlan::Medium,
        91..=FLEET_MAX_NODES => FleetPlan::Large,
        _ => FleetPlan::Flat,
    }
}

/// The seats of one cabinet.
pub fn cabinet_size(plan: FleetPlan) -> u16 {
    match plan {
        FleetPlan::Small => 2,
        FleetPlan::Medium => 7,
        FleetPlan::Large | FleetPlan::Flat => 14,
    }
}

/// How many Nodes stand in each cabinet of a zone when the plan is made: even in a small
/// or medium plan, full cabinets and the rest in a large one. The seats nobody fills are
/// blank panels.
pub fn fill_of(plan: FleetPlan, nodes: usize) -> Vec<u16> {
    let size = usize::from(cabinet_size(plan));
    let cabinets = nodes.div_ceil(size);
    let even = matches!(plan, FleetPlan::Small | FleetPlan::Medium);
    let mut rest = nodes;
    (0..cabinets)
        .map(|index| {
            let here = if even {
                rest.div_ceil(cabinets - index)
            } else {
                rest.min(size)
            };
            rest -= here;
            // At most `size`: the cast keeps it whole.
            here as u16
        })
        .collect()
}

/// The cabinets with their seats: zone by zone (`per_zone` holds the number of cabinets of
/// each), those of a zone one after the other.
pub fn cabinets_of(plan: FleetPlan, per_zone: &[u16]) -> Vec<Cabinet> {
    let size = cabinet_size(plan);
    let mut first: Seat = 0;
    let mut cabinets = Vec::new();
    for (zone, count) in per_zone.iter().enumerate() {
        for _ in 0..*count {
            cabinets.push(Cabinet {
                zone: u16::try_from(zone).unwrap_or(u16::MAX),
                first,
                size,
            });
            first = first.saturating_add(size);
        }
    }
    cabinets
}

// ------------------------------------------------------------------ cell

/// The shared cell of the snapshot: the engine thread publishes, the UI loads. A cell
/// always holds the latest snapshot, so nothing is lost and a resync is free. Cloning it
/// shares it.
#[derive(Debug, Clone)]
pub struct FleetCell {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    current: ArcSwap<FleetSnapshot>,
    wanted: AtomicBool,
}

impl Default for FleetCell {
    fn default() -> Self {
        FleetCell::new()
    }
}

impl FleetCell {
    /// A cell that holds nothing to draw yet, not wanted.
    pub fn new() -> FleetCell {
        FleetCell {
            shared: Arc::new(Shared {
                current: ArcSwap::from_pointee(FleetSnapshot::default()),
                wanted: AtomicBool::new(false),
            }),
        }
    }

    /// The latest snapshot.
    pub fn load(&self) -> Arc<FleetSnapshot> {
        self.shared.current.load_full()
    }

    /// Replaces the snapshot (core side, and the fixtures of the UI).
    pub fn publish(&self, snapshot: FleetSnapshot) {
        self.shared.current.store(Arc::new(snapshot));
    }

    /// The UI wants the snapshot kept up to date (the Overview is on screen), or not any
    /// more. Nothing is sent anywhere: the engine thread reads the flag at its next tick.
    pub fn set_wanted(&self, wanted: bool) {
        self.shared.wanted.store(wanted, Ordering::Relaxed);
    }

    /// Whether the UI wants it.
    pub fn is_wanted(&self) -> bool {
        self.shared.wanted.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fill of the cabinets of each zone, and the zone of each cabinet. The seats
    /// follow each other without a hole.
    fn places(plan: FleetPlan, nodes: &[usize]) -> (Vec<Vec<u16>>, Vec<u16>) {
        let fills: Vec<Vec<u16>> = nodes.iter().map(|count| fill_of(plan, *count)).collect();
        let per_zone: Vec<u16> = fills
            .iter()
            .map(|fill| u16::try_from(fill.len()).expect("a short list"))
            .collect();
        let cabinets = cabinets_of(plan, &per_zone);
        for (index, cabinet) in cabinets.iter().enumerate() {
            assert_eq!(cabinet.size, cabinet_size(plan));
            assert_eq!(
                usize::from(cabinet.first),
                index * usize::from(cabinet.size)
            );
        }
        let zones = cabinets.iter().map(|cabinet| cabinet.zone).collect();
        (fills, zones)
    }

    #[test]
    fn small_and_medium_plans_fill_their_cabinets_evenly() {
        use FleetPlan::{Medium, Small};
        /// A plan, the Nodes of each zone, the fill of their cabinets, the zone of each
        /// cabinet.
        type Case = (
            FleetPlan,
            &'static [usize],
            &'static [&'static [u16]],
            &'static [u16],
        );
        let cases: [Case; 6] = [
            (Small, &[1], &[&[1]], &[0]),
            (Small, &[2, 2, 2], &[&[2], &[2], &[2]], &[0, 1, 2]),
            (Small, &[6], &[&[2, 2, 2]], &[0, 0, 0]),
            (
                Small,
                &[5, 4, 3],
                &[&[2, 2, 1], &[2, 2], &[2, 1]],
                &[0, 0, 0, 1, 1, 2, 2],
            ),
            (
                Medium,
                &[14, 13, 13],
                &[&[7, 7], &[7, 6], &[7, 6]],
                &[0, 0, 1, 1, 2, 2],
            ),
            (Medium, &[40], &[&[7, 7, 7, 7, 6, 6]], &[0; 6]),
        ];
        for (plan, nodes, fills, zones) in cases {
            let (found_fills, found_zones) = places(plan, nodes);
            assert_eq!(found_fills, fills, "{nodes:?}");
            assert_eq!(found_zones, zones, "{nodes:?}");
        }
    }

    #[test]
    fn a_large_plan_fills_its_cabinets_and_leaves_the_rest_in_the_last_one() {
        let (fills, zones) = places(FleetPlan::Large, &[167, 167, 166]);
        let full = |last: u16| [vec![14u16; 11], vec![last]].concat();
        assert_eq!(fills, [full(13), full(13), full(12)]);
        assert_eq!(zones, [[0u16; 12], [1; 12], [2; 12]].concat());
    }

    #[test]
    fn the_plan_follows_the_number_of_nodes() {
        let plans = [0, 12, 13, 90, 91, 500, 501].map(plan_of);
        assert_eq!(
            plans,
            [
                FleetPlan::Small,
                FleetPlan::Small,
                FleetPlan::Medium,
                FleetPlan::Medium,
                FleetPlan::Large,
                FleetPlan::Large,
                FleetPlan::Flat,
            ]
        );
        assert!(fill_of(FleetPlan::Small, 0).is_empty());
        assert!(cabinets_of(FleetPlan::Small, &[]).is_empty());
    }

    #[test]
    fn still_failing_at_a_moment_is_a_prefix() {
        let pod = |since| Unwell {
            since,
            trouble: PodTrouble::CrashLoop,
            namespace: 0,
            seat: None,
        };
        let fleet = FleetSnapshot {
            unwell: Arc::from([pod(None), pod(Some(10)), pod(Some(20))]),
            ..FleetSnapshot::default()
        };
        assert_eq!(fleet.unwell_at(9).len(), 1);
        assert_eq!(fleet.unwell_at(10).len(), 2);
        assert_eq!(fleet.unwell_at(20).len(), 3);
    }

    #[test]
    fn a_new_cell_has_nothing_to_draw_yet() {
        let cell = FleetCell::new();
        assert_eq!(cell.load().epoch, 0);
        assert_eq!(cell.load().source, NodeSource::Waiting);
        assert!(!cell.is_wanted());
        let other = cell.clone();
        other.set_wanted(true);
        other.publish(FleetSnapshot {
            epoch: 3,
            ..FleetSnapshot::default()
        });
        assert!(cell.is_wanted());
        assert_eq!(cell.load().epoch, 3);
    }
}
