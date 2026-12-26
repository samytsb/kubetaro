//! Why a Service, an Ingress or an HTTPRoute does not answer: the way of a request, from the
//! Ingress, or the Gateway and its HTTPRoute, to the Service, its EndpointSlices and its
//! Pods, and the first place where it stops.
//!
//! - [`read`] asks the cluster for what the app does not hold already: the object itself,
//!   the Services of an Ingress, its IngressClass, whether its TLS Secrets exist, the
//!   EndpointSlices and the NetworkPolicies; for an HTTPRoute, its Gateways, their
//!   GatewayClass when no controller answered for them, and the ReferenceGrants of the other
//!   namespaces it sends to. [`read_workloads`] reads the workloads of a namespace, only when
//!   a selector matches no Pod there ([`needs_workloads`]).
//! - [`explain`] puts it together with the Pods the engine already watches, and says where
//!   a request stops ([`kd_api::reach::Reach::breaks`]). It is pure: no request, no clock.
//!
//! # Rules
//!
//! W1 to W7 of `docs/behaviour.md`; here:
//!
//! - **Nothing is sent to the Service.** A way without a break is not a proof that the
//!   Service answers.
//! - **Certain or a lead.** A break is certain when a fact of the cluster proves it: a
//!   `404`, a selector that matches no Pod of a live list, a port name no Pod declares. A
//!   port number no Pod declares is a lead, since `containerPort` is informative. So is
//!   everything that rests on a Pod list that is not live.
//! - **What a controller says is a fact** (the conditions of a Gateway and of an HTTPRoute),
//!   unless it is about an older version of the object, or what was just read says the
//!   contrary: then it is a lead.
//! - **A Service that gets nothing stops nothing**: behind a weight of 0, what is wrong is a
//!   lead.
//! - **A step that is refused** stops nothing: it says which right is missing, proves
//!   nothing, and is not asked again while the same detail is open ([`Refusals`]).
//! - **Fresh addresses win.** The EndpointSlices were just read: when they hold a ready
//!   address, no Pod of an older list says the contrary.
//! - **What is normal is not a break**: a Service without a selector, a headless one, an
//!   ExternalName. A workload scaled to 0 is said as [`BreakGravity::Expected`].
//! - A TLS Secret is looked for in metadata form: its name and whether it exists, and
//!   nothing of what it holds.
//!
//! [`BreakGravity::Expected`]: kd_api::reach::BreakGravity::Expected

mod explain;
mod gateway;
mod gateway_breaks;
mod read;
mod versions;

pub use self::explain::{explain, needs_workloads, pods_mark};
pub use self::read::{ReachFacts, ReadOutcome, Refusals, WorkloadFacts, read, read_workloads};
pub use self::versions::GatewayVersions;

// What the reading of a deletion ([`crate::deletion`]) and the one of who can talk to whom
// share with this one.
pub(crate) use self::explain::pods_read;
pub(crate) use self::read::{Reader, Step, count, forbidden, resource_name, spec, text};
