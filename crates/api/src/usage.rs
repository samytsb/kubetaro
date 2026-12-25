//! The CPU and memory that Pods and Nodes use, as metrics-server measures them, beside
//! what they ask for and what they may take. Plain data for the UI: it is never stored and
//! never sent to a server.
//!
//! metrics-server only knows the present. The app keeps the readings it made since it
//! opened ([`Usage::points`]), at most [`HISTORY_MS`] of them, in memory. A time without a
//! reading is a hole between two points ([`UsageSnapshot::is_hole`]), never a zero.

use std::collections::HashMap;
use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use crate::codes::Code;
use crate::key::ObjectKey;
use crate::time::{DurationMillis, UnixMillis};

/// How long the readings are kept.
pub const HISTORY_MS: DurationMillis = 60 * 60_000;

/// From this share of its limit on, a container is close to it, in percent.
pub const NEAR_LIMIT_PERCENT: u64 = 90;

/// CPU or memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    /// Thousandths of a core.
    Cpu,
    /// MiB.
    Memory,
}

impl Resource {
    /// Both, in the order they are shown.
    pub const ALL: [Resource; 2] = [Resource::Cpu, Resource::Memory];
}

/// One resource of an object: what it uses, asks for and may take. Thousandths of a core,
/// or MiB. `None` is "not known" for what is used, "nothing written" for the two others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meter {
    /// What it uses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used: Option<u32>,
    /// What it asks for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<u32>,
    /// What it may take: the limit of a container, what a Node offers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl Meter {
    /// The end of the bar: the limit; without one, twice the request, or what is used when
    /// it is more. 0: there is nothing to draw.
    pub fn end(&self) -> u32 {
        match self.limit {
            Some(limit) if limit > 0 => limit,
            _ => self
                .request
                .unwrap_or(0)
                .saturating_mul(2)
                .max(self.used.unwrap_or(0)),
        }
    }

    /// The share of the bar that `amount` takes, from 0 to 1.
    pub fn share(&self, amount: u32) -> f64 {
        match self.end() {
            0 => 0.0,
            end => (f64::from(amount) / f64::from(end)).min(1.0),
        }
    }

    /// Whether what is used comes close to the limit ([`NEAR_LIMIT_PERCENT`]). Without a
    /// limit there is nothing to come close to.
    pub fn is_near_limit(&self) -> bool {
        match (self.used, self.limit) {
            (Some(used), Some(limit)) if limit > 0 => {
                u64::from(used) * 100 >= u64::from(limit) * NEAR_LIMIT_PERCENT
            }
            _ => false,
        }
    }
}

/// CPU and memory of an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meters {
    /// Thousandths of a core.
    pub cpu: Meter,
    /// MiB.
    pub memory: Meter,
}

impl Meters {
    /// The meter of `resource`.
    pub fn of(&self, resource: Resource) -> &Meter {
        match resource {
            Resource::Cpu => &self.cpu,
            Resource::Memory => &self.memory,
        }
    }

    /// Whether nothing is known, asked for or limited.
    pub fn is_empty(&self) -> bool {
        *self == Meters::default()
    }

    /// The same requests and limits, with what `used` says is used.
    #[must_use]
    pub fn with_used(mut self, used: Option<Amount>) -> Meters {
        self.cpu.used = used.map(|used| used.cpu_milli);
        self.memory.used = used.map(|used| used.memory_mib);
        self
    }
}

/// CPU and memory used at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Amount {
    /// Thousandths of a core.
    pub cpu_milli: u32,
    /// MiB.
    pub memory_mib: u32,
}

impl Amount {
    /// The amount of `resource`.
    pub fn of(&self, resource: Resource) -> u32 {
        match resource {
            Resource::Cpu => self.cpu_milli,
            Resource::Memory => self.memory_mib,
        }
    }

    /// The sum of the two, never past the largest number.
    #[must_use]
    pub fn plus(self, other: Amount) -> Amount {
        Amount {
            cpu_milli: self.cpu_milli.saturating_add(other.cpu_milli),
            memory_mib: self.memory_mib.saturating_add(other.memory_mib),
        }
    }
}

/// One reading of an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsagePoint {
    /// When the app read it.
    pub at: UnixMillis,
    /// What was used.
    pub used: Amount,
}

/// One container of a Pod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerUsage {
    /// Its name.
    pub name: Arc<str>,
    /// Its CPU and memory.
    pub meters: Meters,
}

/// The usage of a Pod, of a Node or of all the Pods of a workload.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Usage {
    /// The present: the last reading that named it.
    pub meters: Meters,
    /// The readings, the oldest first.
    pub points: Arc<[UsagePoint]>,
    /// The containers of a Pod; empty for a Node and a workload.
    pub containers: Vec<ContainerUsage>,
    /// The Pods of a workload that were measured; 0 for a Pod and a Node.
    pub pods: u32,
}

/// A workload whose Pods are added up.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorkloadKey {
    /// Its namespace.
    pub namespace: Arc<str>,
    /// Its Kubernetes kind (`Deployment`, `StatefulSet`).
    pub kind: Arc<str>,
    /// Its name.
    pub name: Arc<str>,
}

/// Where the readings of the Pods, or of the Nodes, stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageState {
    /// Nothing was answered yet.
    #[default]
    Waiting,
    /// The cluster does not serve `metrics.k8s.io`: metrics-server is not there, or is
    /// stopped.
    NotServed,
    /// 403.
    Forbidden,
    /// Another failure; the last reading, if any, is kept.
    Failed(Code),
    /// Read.
    Ready,
}

/// Every reading at one instant.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UsageSnapshot {
    /// Grows by one at each publication; 0: nothing was read yet.
    pub revision: u32,
    /// The readings of the Pods.
    pub pods_state: UsageState,
    /// The readings of the Nodes.
    pub nodes_state: UsageState,
    /// The last reading.
    pub at: Option<UnixMillis>,
    /// The first reading: where the curves begin.
    pub since: Option<UnixMillis>,
    /// The time between two readings.
    pub every: DurationMillis,
    /// The Pods.
    pub pods: HashMap<ObjectKey, Arc<Usage>>,
    /// The Nodes, by name.
    pub nodes: HashMap<Arc<str>, Arc<Usage>>,
    /// The workloads.
    pub workloads: HashMap<WorkloadKey, Arc<Usage>>,
}

impl UsageSnapshot {
    /// Whether the usage of the Pods can be shown in a list: it was read at least once.
    pub fn measures_pods(&self) -> bool {
        !self.pods.is_empty()
    }

    /// Whether the usage of the Nodes can be shown in a list.
    pub fn measures_nodes(&self) -> bool {
        !self.nodes.is_empty()
    }

    /// The workload `name`.
    pub fn workload(&self, namespace: &str, kind: &str, name: &str) -> Option<&Arc<Usage>> {
        self.workloads.get(&WorkloadKey {
            namespace: Arc::from(namespace),
            kind: Arc::from(kind),
            name: Arc::from(name),
        })
    }

    /// Whether no reading was made between two points that follow each other: the curve
    /// stops at the first and starts again at the second.
    pub fn is_hole(&self, first: UnixMillis, second: UnixMillis) -> bool {
        second - first > self.every.max(1) * 5 / 2
    }
}

/// The latest snapshot, shared by the core and the UI. Cheap to clone.
#[derive(Debug, Clone)]
pub struct UsageCell {
    current: Arc<ArcSwap<UsageSnapshot>>,
}

impl Default for UsageCell {
    fn default() -> Self {
        UsageCell::new()
    }
}

impl UsageCell {
    /// A cell where nothing was read yet.
    pub fn new() -> UsageCell {
        UsageCell {
            current: Arc::new(ArcSwap::from_pointee(UsageSnapshot::default())),
        }
    }

    /// The latest snapshot.
    pub fn load(&self) -> Arc<UsageSnapshot> {
        self.current.load_full()
    }

    /// Replaces the snapshot (core side, and the fixtures of the UI).
    pub fn publish(&self, snapshot: UsageSnapshot) {
        self.current.store(Arc::new(snapshot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_ends_at_the_limit_or_at_twice_the_request() {
        let limited = Meter {
            used: Some(50),
            request: Some(100),
            limit: Some(200),
        };
        assert_eq!(limited.end(), 200);
        assert_eq!(limited.share(50), 0.25);
        let open = Meter {
            limit: None,
            ..limited
        };
        assert_eq!(open.end(), 200);
        let greedy = Meter {
            used: Some(900),
            ..open
        };
        assert_eq!((greedy.end(), greedy.share(900)), (900, 1.0));
        assert_eq!(Meter::default().end(), 0);
        assert_eq!(Meter::default().share(10), 0.0);
    }

    #[test]
    fn only_a_limit_can_be_near() {
        let meter = |used, limit| Meter {
            used,
            request: Some(1),
            limit,
        };
        assert!(meter(Some(90), Some(100)).is_near_limit());
        assert!(!meter(Some(89), Some(100)).is_near_limit());
        assert!(!meter(Some(500), None).is_near_limit());
        assert!(!meter(None, Some(100)).is_near_limit());
    }

    #[test]
    fn a_missed_reading_is_a_hole() {
        let snapshot = UsageSnapshot {
            every: 30_000,
            ..UsageSnapshot::default()
        };
        assert!(!snapshot.is_hole(0, 60_000));
        assert!(snapshot.is_hole(0, 90_000));
    }
}
