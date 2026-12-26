//! A cluster that is not open, read once (Z1 to Z12 of `docs/behaviour.md`): its version, its
//! Nodes, and its problems by the rules of the page "Issues" ([`crate::issues`]).
//!
//! - [`version`] asks for `/version`: a cluster that does not answer stops there.
//! - [`read`] asks for one LIST of each kind the problems come from, and keeps what it decodes
//!   in a [`State`] and in [`KindReadings`], as the live session does from its watches and its
//!   periodic readings.
//! - [`ClusterFacts::reading`] is pure: the same functions as the live session, on that state.
//!   A cluster has the same problems here and once it is open.
//!
//! # What one reading cannot know
//!
//! - Nothing was seen before it: a problem the cluster gives no time for has no age, and nothing
//!   is "resolved".
//! - A Deployment read a moment after its Pods can say something else than they do. The live
//!   session waits a minute before it says so, a reading cannot.
//! - When the account may not list a kind in the whole cluster, it is read in the namespace of
//!   the context, in the ones of the settings and in the ones that hold ExternalSecrets, as in
//!   the live session, but not in the ones the user picked there.
//!
//! # Limits
//!
//! The ones of the page of the upgrade for the lists (40 pages of 500 objects, 64 MiB a page,
//! 60 s a list), the ones of the periodic readings for the others (10 pages of 500 rows, 30 s a
//! page), [`MAX_LISTS`] lists at a time and [`READ_DEADLINE`] in all. What was read before a
//! limit counts, and the reading says that it is not whole.
//!
//! The Secrets and the ConfigMaps are asked in metadata form, and only in the namespaces where a
//! problem could come from one: they tell which problems have the same cause.

mod facts;
mod read;

pub use self::facts::ClusterFacts;
pub use self::read::{MAX_LISTS, READ_DEADLINE, Reach, read, version};

#[cfg(test)]
mod tests;
