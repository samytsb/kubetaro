//! Why an object that somebody deleted is still there: its finalizers, who removes each one,
//! and what stands behind.
//!
//! - [`read`] asks the cluster for what the app does not hold already: the object itself, then
//!   what its kind needs: for a Namespace, the APIServices that do not answer and the objects
//!   its conditions say remain; for a CustomResourceDefinition, the objects of its kind; for a
//!   Pod, its Node; for an object deleted in the foreground, what it owns.
//! - [`explain`] puts it together with the Pods the engine already watches, and says what
//!   keeps the object ([`kd_api::deletion::Deletion::blocks`]). It is pure: no request, no
//!   clock.
//! - [`read_finalizer`] and [`send_removal`] take one finalizer away, after its popup.
//!
//! # Rules
//!
//! B1 to B9 of `docs/behaviour.md`; here:
//!
//! - **Certain or a lead.** What the cluster says of the object is certain: a finalizer, a Pod
//!   that uses the claim, a condition. That a controller does not run is a lead: another one
//!   may do its work.
//! - **A step that is refused** hides nothing: it says which right is missing, and is not
//!   asked again while the same detail is open ([`crate::reach::Refusals`]).
//! - **Few reads**: one page of [`LEFT_LIMIT`] objects for each kind that remains, in metadata
//!   form, [`kd_api::deletion::MAX_LEFT_KINDS`] kinds at most. No watch.
//! - **No value**: a Secret and a ConfigMap are read in metadata form only.

mod controllers;
mod explain;
mod read;
mod remove;
mod says;

pub use self::explain::explain;
pub use self::read::{DeletionFacts, LEFT_LIMIT, ReadOutcome, read};
pub use self::remove::{read_finalizer, removal_body, send_removal};
