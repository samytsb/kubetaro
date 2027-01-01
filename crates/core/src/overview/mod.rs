//! The cluster overview: the dashboard summary and the local history of its counters
//! (user decision "compteurs dans le cache local"; the API is [`kd_api::overview`]).
//!
//! - [`Sampler`] (owned by the engine): counts Pods by status and restarts, successful
//!   and failed ExternalSecret syncs and Warning Event occurrences delta by delta, and
//!   closes them into one [`crate::store::Sample`] per minute, kept in the store of the
//!   partition (minutes for 25 hours, hours for 7 days, see [`crate::store::overview`]).
//! - [`probe`]: the light periodic LISTs of the live host (Nodes, Deployments, claims,
//!   Services, Endpoints, and counts of the other kinds, never Secrets), run on its I/O
//!   thread; their outcomes go to [`Sampler::apply_outcome`].
//! - [`FleetTracker`] (owned by the engine): the seats of the Nodes, their counts and those
//!   of the zones and the namespaces, from the same Pods and the Nodes reading.
//! - [`EsoHistoryIndex`] (owned by the engine): the 24 h history of each ExternalSecret,
//!   from the change journal and the coverage of the sampler.
//! - [`build_summary`] and [`build_series`]: what the engine sends to a subscribed UI.
//!   The Secret count of the summary ([`secrets_overview`]) is the engine's own: the
//!   Secrets of the namespaces it watches, never a cluster-wide count.
//!
//! Series buckets: 1 h is 60 buckets of 1 minute (the minute rows), 24 h is 24 buckets
//! of 1 hour (the hour rows), 7 days is 28 buckets of 6 hours (six hour rows summed),
//! aligned on UTC; the open minute is merged into the last bucket.
//!
//! Nothing here holds a message other than the sanitized text of a Warning Event in the
//! summary, and nothing holds a Secret value: samples are counts and times.

pub mod eso_history;
mod fleet;
mod pods;
pub mod probe;
mod sampler;
mod summary;

pub use self::eso_history::EsoHistoryIndex;
pub use self::fleet::FleetTracker;
pub(crate) use self::fleet::{PodList, RoomsKnown};
pub(crate) use self::pods::key_hash;
pub use self::pods::{PodClass, PodTracker, pod_class, restart_total};
pub use self::probe::{
    NodeFacts, NodeRow, Probe, ProbeOutcome, ProbePacing, ProbeResult, ProbeSchedule, ProbeValue,
    ServedCrds, run_probes,
};
pub use self::sampler::{
    CLOCK_JUMP_MS, EVENT_BASELINE_MAX_AGE_MS, GRACE_MS, Gauges, HOLE_MS, MAX_EVENT_BASELINES,
    MinuteClosed, READING_MAX_AGE_MS, Sampler,
};
pub use self::summary::{
    build_series, build_summary, counter_sources_live, gauges, kind_freshness, secrets_overview,
};
