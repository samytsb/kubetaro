//! The volumes nearly full (I3): one issue per claim, on the claim, with the Pods that mount it.
//!
//! The host asks the Prometheus the user picked for them
//! ([`crate::usage_history::read_full_volumes`]); without one there is none. Only the claims that
//! a Pod held by the app mounts make an issue: the kubelet measures no other, and what a
//! Prometheus kept of a Pod that went, or of a namespace the user does not see, is not told.

use std::collections::{BTreeMap, HashMap};

use kd_api::ObjectKey;
use kd_api::issues::{IssueArea, IssueObject, IssueReason, IssueSeverity, VolumeFill};
use kd_api::volume_usage::CRITICAL_PERMILLE;

use super::Draft;
use crate::model::State;

/// A claim whose volume is nearly full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullVolume {
    /// The claim.
    pub claim: ObjectKey,
    /// How full its volume is.
    pub fill: VolumeFill,
}

/// One issue per claim of `volumes` that a Pod of `state` mounts.
pub(crate) fn full_volumes(state: &State, volumes: &[FullVolume]) -> Vec<Draft> {
    if volumes.is_empty() {
        return Vec::new();
    }
    let mut drafts: BTreeMap<(&str, &str), Draft> = BTreeMap::new();
    let wanted: HashMap<(&str, &str), &FullVolume> = volumes
        .iter()
        .map(|volume| {
            let namespace = volume.claim.namespace.as_deref().unwrap_or_default();
            ((namespace, volume.claim.name.as_str()), volume)
        })
        .collect();
    for (key, pod) in state.pods.iter().filter(|(_, pod)| !pod.has_ended()) {
        let namespace = key.namespace.as_deref().unwrap_or_default();
        for claim in &pod.pvc_claims {
            let name: &str = claim;
            if let Some((claim, volume)) = wanted.get_key_value(&(namespace, name)) {
                drafts
                    .entry(*claim)
                    .or_insert_with(|| draft(volume))
                    .affect(key.clone(), "Pod", None);
            }
        }
    }
    drafts.into_values().collect()
}

fn draft(volume: &FullVolume) -> Draft {
    let severity = if volume.fill.filled.permille() >= CRITICAL_PERMILLE {
        IssueSeverity::Critical
    } else {
        IssueSeverity::NeedsAttention
    };
    let cause = IssueObject {
        key: volume.claim.clone(),
        kind: "PersistentVolumeClaim".to_string(),
        // The numbers are in the facts only: these two are read by the assistant (M18).
        state: None,
        message: None,
        message_at: None,
    };
    let reason = IssueReason::VolumeNearlyFull;
    let mut draft = Draft::new(reason, severity, IssueArea::Storage, cause);
    draft.issue.facts.volume = Some(volume.fill);
    draft
}
