//! The objects that do not go away: one issue each, "Needs attention", which leads to the page
//! of its deletion ([`crate::deletion`]).
//!
//! - Only what the app reads already: the Pods and the ExternalSecrets of the watches, the
//!   claims, the Applications and the Certificates of the periodic readings, the Namespaces of
//!   their table. Another kind is not here: only opening it says that it is stuck.
//! - An object is stuck here [`ISSUE_AFTER_MS`] after the time it had to be gone
//!   (`deletionTimestamp`, which holds the time a Pod has to stop).

use kd_api::deletion::ISSUE_AFTER_MS;
use kd_api::issues::{IssueArea, IssueObject, IssueReason, IssueSeverity};
use kd_api::overview::{DeletingObject, KindReadings};
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::Draft;
use crate::model::State;

/// One issue per object stuck at `now`; `namespaces` are those that are being deleted.
pub(crate) fn stuck_issues(
    state: &State,
    readings: &KindReadings,
    namespaces: &[DeletingObject],
    now: UnixMillis,
) -> Vec<Draft> {
    let mut drafts = Vec::new();
    let mut add = |key: &ObjectKey, kind: &str, area: IssueArea, at: UnixMillis| {
        if now.saturating_sub(at) >= ISSUE_AFTER_MS {
            drafts.push(stuck(key, kind, area, at));
        }
    };
    let watched = |kind: Kind| kind.as_str();
    for (key, pod) in &state.pods {
        if let Some(at) = pod.meta.deleted_at {
            add(key, watched(Kind::Pod), IssueArea::Workloads, at);
        }
    }
    for (key, external_secret) in &state.external_secrets {
        if let Some(at) = external_secret.meta.deleted_at {
            let kind = watched(Kind::ExternalSecret);
            add(key, kind, IssueArea::ExternalSecrets, at);
        }
    }
    let read = [
        (namespaces, "Namespace", IssueArea::Cluster),
        (
            (readings.persistent_volume_claims.value()).map_or(&[][..], |read| &read.deleting),
            "PersistentVolumeClaim",
            IssueArea::Storage,
        ),
        (
            (readings.applications.value()).map_or(&[][..], |read| &read.deleting),
            "Application",
            IssueArea::ArgoCd,
        ),
        (
            (readings.certificates.value()).map_or(&[][..], |read| &read.deleting),
            "Certificate",
            IssueArea::CertManager,
        ),
    ];
    for (objects, kind, area) in read {
        for object in objects {
            add(&object.key, kind, area, object.at);
        }
    }
    drafts
}

fn stuck(key: &ObjectKey, kind: &str, area: IssueArea, at: UnixMillis) -> Draft {
    let cause = IssueObject {
        key: key.clone(),
        kind: kind.to_string(),
        state: Some("Terminating".to_string()),
        message: None,
        message_at: None,
    };
    let reason = IssueReason::StuckDeletion;
    let mut draft = Draft::new(reason, IssueSeverity::NeedsAttention, area, cause);
    draft.since_at(Some(at));
    draft.affect(key.clone(), kind, Some(reason));
    draft
}
