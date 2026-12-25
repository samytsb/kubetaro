//! The rights the RBAC of the cluster gives (Q1 to Q8 of `docs/behaviour.md`): who can do
//! something ([`who`]) and what an account can do ([`account`]).
//!
//! # Rules
//!
//! The evaluation is the one of the RBAC authorizer of the API server
//! (`plugin/pkg/auth/authorizer/rbac`, `pkg/registry/rbac/validation`,
//! `pkg/apis/rbac/v1/evaluation_helpers.go`), read the other way round: it starts from the
//! bindings, not from a request.
//!
//! - **Rights only add up.** There is no deny in RBAC, so an answer is a union, and what
//!   could not be read can only add to it.
//! - **`*`** is every group, every verb, or every resource with its subresources. `pods` is
//!   not `pods/log`; `*/scale` is the `scale` of every resource.
//! - **A RoleBinding** gives the rules of its role, a ClusterRole or not, in its namespace.
//!   It gives nothing on what has no namespace nor on a URL, but for the namespace itself:
//!   the API server takes `/api/v1/namespaces/a` as a request inside `a`.
//! - **`resourceNames`** match a request that has a name. `deletecollection` never has one.
//!   `create` has one when an apply or a `PUT` makes the object, `list` and `watch` with a
//!   `metadata.name` field selector: these stay, with their names.
//! - **A role that does not exist** gives nothing, and the other bindings still count. One
//!   that could not be read is not the same thing: [`Found::Unread`].
//! - **An aggregated ClusterRole** has its rules written in it by its controller: they are
//!   read as they are.
//!
//! The evaluation is pure: no I/O, no clock. [`read`] is the only part that asks the API
//! server. The names are cleaned for display when they are read, once, so that the account of
//! a row asks for what the row says.

mod account;
mod model;
mod read;
mod rules;
#[cfg(test)]
mod tests;
mod who;

pub use self::account::account;
pub use self::model::{Binding, Found, Page, Rbac, Role, Rule};
pub use self::read::{MAX_NAMESPACES, Reading, read};
pub use self::rules::Served;
pub use self::who::who;
