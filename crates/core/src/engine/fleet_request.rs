//! The Nodes and the Pods of the Overview in the engine ([`crate::overview::FleetTracker`],
//! [`kd_api::fleet`]).
//!
//! - The tracker follows every Pod, whatever screen is shown: a seat never depends on it.
//!   The engine tells it which Pods it sees and whether the host is offline.
//! - While the UI wants the snapshot ([`FleetCell::set_wanted`]), it is published into its
//!   cell: at once when the UI starts to want it, then when it changed, at most every
//!   [`kd_api::fleet::FLEET_INTERVAL_MS`]. No event is sent: the host wakes the UI when
//!   [`Engine::fleet_revision`] moved.
//! - The seats belong to the context, not to the partition: the next engine of the same
//!   context takes them over ([`Engine::take_fleet`], [`Engine::restore_fleet`]).

use kd_api::fleet::{FleetCell, PodCoverage};
use kd_api::{Freshness, Kind, UnixMillis};

use super::Engine;
use crate::overview::{FleetTracker, PodList, RoomsKnown};

/// The tracker and the cell it is published into.
#[derive(Debug)]
pub(crate) struct Fleet {
    pub(crate) tracker: FleetTracker,
    cell: FleetCell,
    /// The scopes of the Pods changed: what the engine sees must be told again.
    pub(crate) coverage_changed: bool,
    /// What the usage of the Nodes was last added up with.
    rooms_known: RoomsKnown,
}

impl Fleet {
    /// Nothing is known yet: a new engine.
    pub(crate) fn new(cell: FleetCell) -> Self {
        Fleet {
            tracker: FleetTracker::default(),
            cell,
            coverage_changed: true,
            rooms_known: RoomsKnown::default(),
        }
    }
}

impl Engine {
    /// Moves the seats on, and publishes a snapshot when the UI wants it and it is due.
    pub(super) fn tick_fleet(&mut self, now: UnixMillis) {
        if std::mem::take(&mut self.fleet.coverage_changed) {
            let (coverage, list) = self.pods_seen();
            self.fleet.tracker.coverage(coverage, list);
        }
        // What a Node offers and is asked for, and the new size of a Pod, do not wait for the
        // next reading of metrics-server. What is lost does: it is often back at once.
        let rooms_known = self.fleet.tracker.rooms_known();
        if rooms_known > self.fleet.rooms_known || self.usage.resized {
            self.recount_usage();
        }
        self.fleet.rooms_known = rooms_known;
        let counts = self.overview.sampler.pods().counts();
        let wanted = self.fleet.cell.is_wanted();
        if let Some(snapshot) = self.fleet.tracker.tick(now, wanted, counts) {
            self.fleet.cell.publish(snapshot);
        }
    }

    /// Which Pods the engine holds: those of the cluster, or of some namespaces.
    fn pods_seen(&self) -> (PodCoverage, PodList) {
        let mut namespaces = 0;
        let mut refused = false;
        for (scope, freshness) in &self.state.freshness {
            if scope.kind != Kind::Pod {
                continue;
            }
            let holds = matches!(
                freshness,
                Freshness::Live | Freshness::PossiblyStale { .. } | Freshness::Cache { .. }
            );
            match &scope.namespace {
                None if holds => {
                    let list = if self.covered_cluster_wide(Kind::Pod) {
                        PodList::Complete
                    } else {
                        PodList::Partial
                    };
                    return (PodCoverage::All, list);
                }
                None => refused |= matches!(freshness, Freshness::Forbidden { .. }),
                Some(_) if holds => namespaces += 1,
                Some(_) => {}
            }
        }
        match namespaces {
            0 if refused => (PodCoverage::Namespaces(0), PodList::Missing),
            0 => (PodCoverage::All, PodList::Missing),
            _ => (PodCoverage::Namespaces(namespaces), PodList::Partial),
        }
    }

    /// Whether the engine holds Pods it can speak of: listed, or from the cache.
    pub fn holds_pods(&self) -> bool {
        self.pods_seen().1 != PodList::Missing
    }

    /// The namespaces whose Pods the engine holds; `None`: every one.
    pub fn namespaces_of_pods(&self) -> Option<std::collections::HashSet<String>> {
        let mut held = std::collections::HashSet::new();
        for (scope, freshness) in &self.state.freshness {
            let holds = matches!(
                freshness,
                Freshness::Live | Freshness::PossiblyStale { .. } | Freshness::Cache { .. }
            );
            if scope.kind != Kind::Pod || !holds {
                continue;
            }
            held.insert(scope.namespace.as_ref()?.to_string());
        }
        Some(held)
    }

    /// The host has no connection (or has one again): without the Nodes, the seats are then
    /// given from the Pods of the cache.
    pub fn note_offline(&mut self, offline: bool) {
        self.fleet.tracker.note_offline(offline);
    }

    /// The revision of the last snapshot published: the host wakes the UI when it moved.
    pub fn fleet_revision(&self) -> u32 {
        self.fleet.tracker.revision()
    }

    /// What the next engine of this context keeps: the seats of the Nodes and the counts.
    pub fn take_fleet(&mut self) -> FleetTracker {
        std::mem::take(&mut self.fleet.tracker)
    }

    /// Takes over the seats of the previous engine of this context. Call it before
    /// [`Engine::load_snapshot`], which then drops the Pods its state does not hold.
    pub fn restore_fleet(&mut self, tracker: FleetTracker) {
        self.fleet.tracker = tracker;
        self.fleet.coverage_changed = true;
    }
}
