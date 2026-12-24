//! The words of the CPU and memory used: the section of a detail, the tooltips of the bars
//! in the lists, and what is said when metrics-server gives nothing (`docs/behaviour.md`,
//! M1 to M5).
//!
//! Every number has its name before it ("Used: 120m"), so that no word has to agree with it.

/// Keys of the usage, so that the UI never spells a key by hand.
pub mod keys {
    /// "Allocatable": what a Node offers to its Pods, the end of its bar.
    pub const ALLOCATABLE: &str = "usage.allocatable";
    /// "The last reading of metrics-server failed ({code}).": the numbers may be old.
    pub const FAILED: &str = "usage.failed";
    /// "Usage is not measured: this account may not read metrics.k8s.io (403)."
    pub const FORBIDDEN: &str = "usage.forbidden";
    /// "Limit": what the containers may take.
    pub const LIMIT: &str = "usage.limit";
    /// "no limit", in the place of the limit.
    pub const NO_LIMIT: &str = "usage.no_limit";
    /// "not measured", in the place of what is used.
    pub const NOT_MEASURED: &str = "usage.not_measured";
    /// "Usage is not measured: this cluster has no metrics-server, or it is stopped."
    pub const NOT_SERVED: &str = "usage.not_served";
    /// "metrics-server has measured nothing here yet.": a Pod that did not start, a workload
    /// without a Pod.
    pub const NOTHING: &str = "usage.nothing";
    /// "{share} of allocatable": what is used of a Node.
    pub const OF_ALLOCATABLE: &str = "usage.of_allocatable";
    /// "{share} of the limit".
    pub const OF_LIMIT: &str = "usage.of_limit";
    /// "{share} of the request": far under 100 %, the Pods reserve too much.
    pub const OF_REQUESTED: &str = "usage.of_requested";
    /// "{name}: {value}": one number of a tooltip.
    pub const PART: &str = "usage.part";
    /// "Highest: {value} at {time}": the top of the curve.
    pub const PEAK: &str = "usage.peak";
    /// "Requested": what the containers ask for.
    pub const REQUESTED: &str = "usage.requested";
    /// "Measured since {time}": the curve begins when the app opened.
    pub const SINCE: &str = "usage.since";
    /// "Sum of {count} measured Pods" (counted): under the curves of a workload.
    pub const SUM: &str = "usage.sum";
    /// "Usage": the title of the section of a detail.
    pub const TITLE: &str = "usage.title";
    /// "Used": what metrics-server measured.
    pub const USED: &str = "usage.used";
    /// "First reading in progress…"
    pub const WAITING: &str = "usage.waiting";
}

/// Every key of [`keys`] (counted keys without their suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::ALLOCATABLE,
    keys::FAILED,
    keys::FORBIDDEN,
    keys::LIMIT,
    keys::NO_LIMIT,
    keys::NOT_MEASURED,
    keys::NOT_SERVED,
    keys::NOTHING,
    keys::OF_ALLOCATABLE,
    keys::OF_LIMIT,
    keys::OF_REQUESTED,
    keys::PART,
    keys::PEAK,
    keys::REQUESTED,
    keys::SINCE,
    keys::SUM,
    keys::TITLE,
    keys::USED,
    keys::WAITING,
];
