//! What the Deployments, the StatefulSets and the DaemonSets ask for, beside what they used
//! over 7 days, and the values proposed (rules M11 to M18 of `docs/behaviour.md`).
//!
//! - [`inventory`]: the workloads, from the Pods the app already watches. No request.
//! - [`groups`], [`read_group`]: what they used, asked of the Prometheus of the user in groups
//!   of namespaces, through the API server ([`Measures`]).
//! - [`read_scalers`]: the autoscalers that look at their requests.
//! - [`weigh`]: the rule ([`advise`]), and the order of the page.
//! - [`read_template`], [`open_row`]: the YAML to copy for one of them.
//!
//! Nothing is asked again by itself, and nothing is stored nor logged.

mod answer;
mod query;
mod read;
mod rule;
mod scalers;
mod template;
mod workloads;

#[cfg(test)]
mod tests;

pub use self::read::{MAX_ANSWER_BYTES, Measures, is_about_the_group, read_group};
pub use self::rule::{Advice, Aims, Used, advise, round_cpu, round_memory};
pub use self::scalers::{ScalerVersions, Scalers, read_scalers};
pub use self::template::{Template, open_row, read_template};
pub use self::workloads::{GROUP_CONTAINERS, GROUP_NAMESPACES, Held, groups, inventory, weigh};
