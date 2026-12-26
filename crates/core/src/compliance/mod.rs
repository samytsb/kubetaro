//! The rules of Kyverno and of Gatekeeper: which ones there are, who breaks them, and the few
//! changes the app makes in them (rules X11 to X20 of `docs/behaviour.md`).
//!
//! - [`PolicyKinds`]: the kinds of rules and of exceptions the cluster serves. None of them:
//!   nothing is read.
//! - [`read_definitions`]: the rules, their exceptions, the models of Gatekeeper and the
//!   Deployments of the engines. Who breaks a rule of Kyverno is in the reports, which
//!   [`crate::scans`] reads; a constraint of Gatekeeper says it itself.
//! - [`ComplianceBoard`]: all that brought together. Pure.
//! - [`read_order`], [`send_order`]: one change of one rule, read again just before.
//! - [`refused_by`]: the rules a refusal of the cluster names.
//! - [`starters`]: the rules to start from, written by us.
//!
//! What a rule holds and the app does not need (the names of the Secrets of a registry, the
//! keys, the expressions) is dropped as the rule is read. Nothing is asked again by itself, and
//! nothing is stored nor logged.

mod board;
mod engine;
mod exception;
mod gatekeeper;
mod kyverno;
mod orders;
mod read;
mod refusal;
mod starter;
mod wire;

#[cfg(test)]
mod tests;

pub use self::board::{ComplianceBoard, Listed};
pub use self::exception::also_covered;
pub use self::orders::{OrderContext, read_order, send_order};
pub use self::read::{Definitions, NotRead, PolicyKind, PolicyKinds, gap, read_definitions};
pub use self::refusal::{NamedRule, refused_by};
pub use self::starter::{STARTERS, Starter, starters};
