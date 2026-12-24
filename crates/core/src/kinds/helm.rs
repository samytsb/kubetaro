//! The hooks of the releases of Helm in the generic browser ([`crate::helm`] builds their
//! rows): the severity of a release comes from the status of its latest revision.
//!
//! `failed` fails; an operation under way (`pending-install`, `pending-upgrade`,
//! `pending-rollback`, `uninstalling`) progresses, then needs attention once it has lasted
//! [`STUCK_MILLIS`]: Helm refuses any other operation on the release until it ends.
//! `uninstalled` (kept with `--keep-history`) and `superseded` say nothing.

use kd_api::helm::columns;
use kd_api::resources::{KindCategory, ResourceKind};
use kd_api::rows::Severity;
use kd_api::view::{ListView, ViewMarks};

use super::{KindEnricher, KindRef, RowCells};

pub use kd_api::helm::GROUP;

/// After this long, an operation of Helm that did not end was most likely cut: `helm`
/// gives up after 5 minutes by default.
pub const STUCK_MILLIS: i64 = 15 * 60_000;

/// The hooks of the releases.
#[derive(Debug, Clone, Copy, Default)]
pub struct HelmKinds;

impl KindEnricher for HelmKinds {
    fn category(&self) -> KindCategory {
        KindCategory::Helm
    }

    fn kinds(&self) -> &'static [KindRef] {
        &[crate::helm::KIND]
    }

    fn severity(&self, _kind: &ResourceKind, row: RowCells<'_>) -> Severity {
        match row.text(columns::STATUS) {
            Some("deployed") => Severity::Healthy,
            Some("failed") => Severity::Failing,
            Some(status) if is_running(status) => match (row.date(columns::UPDATED), row.now) {
                (Some(since), Some(now)) if now - since >= STUCK_MILLIS => Severity::Warning,
                _ => Severity::Progressing,
            },
            _ => Severity::Unknown,
        }
    }

    fn views(&self, _kind: &ResourceKind) -> &'static [ListView] {
        &[ListView::Failing, ListView::Warning, ListView::Progressing]
    }

    fn view_marks(&self, _kind: &ResourceKind, row: RowCells<'_>, severity: Severity) -> ViewMarks {
        super::severity_marks(severity).with_if(
            ListView::Progressing,
            row.text(columns::STATUS).is_some_and(is_running),
        )
    }
}

/// Whether Helm works on the release.
fn is_running(status: &str) -> bool {
    status.starts_with("pending-") || status == "uninstalling"
}
