//! Why a workload does not get the Pods it should: the road of a scale-up, from the
//! ScaledObject of KEDA and the HorizontalPodAutoscaler to the workload, its new Pods and the
//! room on the Nodes, and the step that blocks.
//!
//! - [`read`] asks the cluster for what the app does not hold already: the autoscaler, its
//!   workload, the object of KEDA that owns it, and the API of a metric that fails.
//! - [`waiting_pod`] finds, among the Pods the engine watches, the one of them that waits for
//!   room for the longest; [`read_room`] then asks whether something adds a Node for it.
//! - [`explain`] puts it together, and says which step blocks
//!   ([`kd_api::scaling::Scaling::blocks`]). It is pure: no request, no clock.
//!
//! # Rules
//!
//! A1 to A9 of `docs/behaviour.md`; here:
//!
//! - **The controllers say it first.** What the autoscaler, KEDA, the scheduler and Karpenter
//!   write of themselves is a fact; what the app works out from numbers is a lead.
//! - **What is proven goes before a lead**, what is broken before what is limited, and what is
//!   limited before what somebody chose; among equals, the first one on the road.
//! - **No block is an answer.** "3 Pods are enough" is said with its numbers, and when nothing
//!   explains, the steps say what was read.
//! - **An autoscaler of the Nodes that is not seen is not one that is absent.**
//! - **A step that is refused** stops nothing: it says which right is missing, proves nothing,
//!   and is not asked again while the same detail is open.
//! - **Nothing of the metadata of a trigger of KEDA leaves the reading**, and what looks like
//!   a secret is taken out of each message (the module `clean`).

mod autoscaler;
mod clean;
mod explain;
mod groups;
mod keda;
mod read;
mod says;

pub use self::clean::hide_trigger_values;
pub use self::explain::{WaitingPod, explain, waiting_mark, waiting_pod};
pub use self::read::{ReadOutcome, RoomFacts, ScalingFacts, read, read_room};
