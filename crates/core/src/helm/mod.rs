//! Helm releases: the list and the history from the labels of the Secrets of Helm, the
//! content of one revision on request, and what an upgrade or a roll back does. Nothing here
//! writes in the cluster: a change is made by the `helm` of the user ([`Helm`]).
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::helm::{ContentOutcome, read_content};
//!
//! let release = kd_api::helm::release_key("shop", "web");
//! match read_content(&*transport, &release, 3).await {
//!     ContentOutcome::Read(content) => { /* the UI only */ let _ = content; }
//!     ContentOutcome::Failed { code, params } => { let _ = (code, params); }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **The list and the history** (`list`): LIST and WATCH of the Secrets labelled
//!   `owner=helm`, in the metadata form only (`crate::watch` refuses any other form):
//!   the content of a release is never asked for. The releases are a kind of the generic
//!   browser: [`crate::resources::run_table`] and [`crate::resources::fetch_object`] come
//!   here for it ([`is_releases`]), so its table, its detail and the reads of the
//!   assistant hold labels only.
//! - **The content** (`content`): [`read_content`] sends the one full `GET` of
//!   [`crate::secret_values`], for the Secret of one revision, then unpacks it with a
//!   limit ([`MAX_CONTENT_BYTES`]).
//! - **The APIs a revision names** (`apis`): [`read_apis`] sends the same `GET` and keeps the
//!   `apiVersion` and the `kind` of the objects of its manifest, for the page of the upgrade.
//! - **A change** starts from the same read, whole this time (`revision`). `program` says
//!   how `helm` is run and stopped, `chart` keeps the chart in one private file, `versions`
//!   reads the repositories of the user, and `review` compares two revisions without showing
//!   the text of a Secret.
//!
//! Depends on `auth` (how a program is run), `edit` (reading YAML), `kinds`, `live`, `watch`,
//! `resources` (the feed of a table), `rollout` (the path diff), `secret_values`, `yaml` and
//! `kd-api`.

mod apis;
mod chart;
mod content;
mod list;
mod program;
mod review;
mod revision;
mod versions;

use kd_api::helm::{GROUP, KIND_NAME, RELEASES, VERSION, releases};
use kd_api::resources::{KindCategory, ResourceKind};

use crate::kinds::{KindRef, resource_kind};

pub use self::apis::read_apis;
pub use self::chart::{PrivateFolder, sweep};
pub use self::content::{ContentOutcome, MAX_CONTENT_BYTES, read_content};
pub use self::list::{fetch_release, run_releases, summary_of};
pub use self::program::{Call, Helm, HelmEnd, HelmVersion, Output, Place, Refused, Remote, Stop};
pub use self::review::review;
pub use self::revision::{
    ChartArchive, Revision, Upgradable, made, read_revision, read_upgradable, second_document,
    simulated,
};
pub use self::versions::chart_versions;

/// The kind of the releases, as a group file writes a kind.
pub(crate) const KIND: KindRef = KindRef::namespaced(GROUP, VERSION, RELEASES, KIND_NAME);

/// The start of the name of every Secret of Helm.
const SECRET_PREFIX: &str = "sh.helm.release.v1.";

/// The name of the Secret of `revision` of the release `name`.
fn secret_name(name: &str, revision: u32) -> String {
    format!("{SECRET_PREFIX}{name}.v{revision}")
}

/// Whether `kind` is the kind of the releases.
pub fn is_releases(kind: &ResourceKind) -> bool {
    kind.id == releases()
}

/// Adds the kind of the releases to `kinds` when the Secrets can be listed: a release is
/// read from them.
pub fn add_releases(kinds: &mut Vec<ResourceKind>) {
    let Some(secrets) = kinds
        .iter()
        .find(|kind| kind.is_secret() && kind.can_list)
        .cloned()
    else {
        return;
    };
    kinds.retain(|kind| !is_releases(kind));
    kinds.push(ResourceKind {
        can_watch: secrets.can_watch,
        ..resource_kind(&KIND, KindCategory::Helm)
    });
}

#[cfg(test)]
mod change_tests;
#[cfg(test)]
mod tests;
