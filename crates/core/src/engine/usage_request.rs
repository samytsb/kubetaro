//! The CPU and memory used, in the engine ([`crate::usage`], [`kd_api::usage`]).
//!
//! - The host hands over each reading of metrics-server ([`Engine::apply_usage_reading`]).
//!   The rows of the Pods then show it, and a snapshot is published into its cell. No event
//!   is sent: the host wakes the UI when [`Engine::usage_revision`] moved.
//! - A new number in a row is not a change of the object: it counts neither as an update of
//!   a frozen order nor for the highlight rule ([`crate::table::Table::refresh`]).
//! - The readings belong to the context, not to the partition: the next engine of the same
//!   context takes them over ([`Engine::take_usage`], [`Engine::restore_usage`]).

use kd_api::usage::{Meters, UsageCell, UsageSnapshot};

use super::Engine;
use crate::usage::{UsageReading, UsageTracker};

/// The tracker and the cell it is published into.
#[derive(Debug)]
pub(crate) struct UsageRequest {
    pub(crate) tracker: UsageTracker,
    cell: UsageCell,
    /// A Pod asks for something else than when the usage was last added up.
    pub(crate) resized: bool,
}

impl UsageRequest {
    /// Nothing was read yet: a new engine.
    pub(crate) fn new(cell: UsageCell) -> Self {
        cell.publish(UsageSnapshot::default());
        UsageRequest {
            tracker: UsageTracker::default(),
            cell,
            resized: false,
        }
    }
}

impl Engine {
    /// Records a reading of metrics-server and publishes what it changes.
    pub fn apply_usage_reading(&mut self, reading: &UsageReading) {
        self.usage.tracker.read(reading, &self.state);
        self.show_usage();
    }

    /// The list of the Pods is complete, one of them has a new size, or more is known of the
    /// Nodes: what a Pod asks for and what a Node offers do not wait for the next reading.
    pub(super) fn recount_usage(&mut self) {
        self.usage.resized = false;
        if self.usage.tracker.recount(&self.state) {
            self.show_usage();
        }
    }

    /// Writes what is used into the rows of the Pods, and publishes the snapshot.
    fn show_usage(&mut self) {
        for key in self.state.pods.keys() {
            let used = self.usage.tracker.used(key);
            self.pods
                .refresh(key, |row| row.meters = row.meters.with_used(used));
        }
        let rooms = self.fleet.tracker.rooms();
        let snapshot = self.usage.tracker.snapshot(&self.state, rooms);
        self.usage.cell.publish(snapshot);
    }

    /// What each Node uses, is asked for and offers, for the list of the Nodes.
    pub fn node_meters(&self) -> Vec<(String, Meters)> {
        self.usage
            .cell
            .load()
            .nodes
            .iter()
            .map(|(name, usage)| (name.to_string(), usage.meters))
            .collect()
    }

    /// The CPU (thousandths of a core) and the memory (MiB) all the Nodes offer together;
    /// `None` until they are read.
    pub fn offered(&self) -> Option<(u64, u64)> {
        self.fleet
            .tracker
            .rooms()
            .filter_map(|(_, room)| {
                let whole = |limit: Option<u32>| limit.map(u64::from);
                Some((whole(room.cpu.limit)?, whole(room.memory.limit)?))
            })
            .reduce(|sum, own| (sum.0 + own.0, sum.1 + own.1))
    }

    /// The revision of the last snapshot: the host wakes the UI when it moved.
    pub fn usage_revision(&self) -> u32 {
        self.usage.tracker.revision()
    }

    /// What the next engine of this context keeps: the readings of the last hour.
    pub fn take_usage(&mut self) -> UsageTracker {
        std::mem::take(&mut self.usage.tracker)
    }

    /// Takes over the readings of the previous engine of this context. Call it after
    /// [`Engine::load_snapshot`]: the rows it built then show them.
    pub fn restore_usage(&mut self, tracker: UsageTracker) {
        self.usage.tracker = tracker;
        self.show_usage();
    }
}
