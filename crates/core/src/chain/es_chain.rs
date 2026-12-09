//! The chain of an ExternalSecret, started from the ESO table: its store, the
//! ExternalSecret itself, and the Secret it writes.

use kd_api::chain::{Certainty, TrackSeverity};
use kd_api::rows::EsoSyncState;
use kd_api::{Code, Kind, ObjectKey, Params, UnixMillis};

use crate::model::eso::CreationPolicy;
use crate::model::{ExternalSecret, State, sync_state};

use super::draft::{ChainDraft, EdgeDraft, Finding, NodeDraft, fix};
use super::eso_branch::{
    EsoBranch, add_branch_findings, add_eso_branch, object_params, scope_certainty,
};
use super::lookup::{Presence, is_certain, lookup, node_freshness};

/// Builds the chain of the ExternalSecret `start`.
///
/// Rules: the ExternalSecret fails (error); it never reported its state (no `Ready`
/// condition: a probable warning, so the chain never says "no anomaly" for it); its store
/// is not ready or cannot be read; an entry uses its own store; it says it is synced but
/// the Secret it writes is absent, proven by a live list or a targeted GET (warning).
pub(crate) fn external_secret_chain(
    state: &State,
    start: &ObjectKey,
    external_secret: &ExternalSecret,
    now: UnixMillis,
) -> ChainDraft {
    let mut draft = ChainDraft::new(start);
    let branch = add_eso_branch(&mut draft, state, start, external_secret, now);
    let sync = sync_state(external_secret, now);
    let store_severity = if branch.failing {
        TrackSeverity::Error
    } else {
        TrackSeverity::Warning
    };
    add_branch_findings(&mut draft, state, &branch, &[], store_severity);
    if branch.failing {
        draft.add_finding(Finding {
            rule: Code::RuleExternalSecretFailing,
            severity: TrackSeverity::Error,
            certainty: scope_certainty(state, start),
            blamed: start.clone(),
            params: Params::new(),
            path: branch.upstream(),
            fixes: branch.fixes(None),
        });
    } else if sync == EsoSyncState::Unknown {
        draft.add_finding(Finding {
            rule: Code::RuleExternalSecretFailing,
            severity: TrackSeverity::Warning,
            certainty: Certainty::Probable,
            blamed: start.clone(),
            params: Params::new(),
            path: branch.upstream(),
            fixes: branch.unknown_state_fixes(),
        });
    }
    if external_secret.target.creation_policy != CreationPolicy::None {
        let claims_synced = matches!(sync, EsoSyncState::Synced | EsoSyncState::Late);
        add_written_secret(&mut draft, state, &branch, claims_synced, now);
    }
    draft
}

/// Adds the Secret the ExternalSecret writes, with the "writes" edge. With
/// `creationPolicy: None` there is no such edge.
///
/// When the ExternalSecret `claims_synced`, a Secret proven absent (live list or targeted
/// GET) gives a warning: ESO should have written it. When it fails or never reported its
/// state, its own track already explains the absence.
fn add_written_secret(
    draft: &mut ChainDraft,
    state: &State,
    branch: &EsoBranch<'_>,
    claims_synced: bool,
    now: UnixMillis,
) {
    let start = &branch.key;
    let secret_key = ObjectKey {
        kind: Kind::Secret,
        namespace: start.namespace.clone(),
        name: branch.external_secret.target_secret_name().to_string(),
    };
    draft.cross_object(&secret_key);
    let presence = lookup(state, &state.secrets, &secret_key);
    let reason = match &presence {
        Presence::Present(_) => Code::ReasonHealthy,
        Presence::Absent => Code::ReasonObjectAbsent,
        Presence::Forbidden => Code::ReasonObjectForbidden,
        Presence::Undecoded { .. } => Code::ReasonObjectUndecoded,
    };
    let freshness = node_freshness(state, &secret_key, &presence, now);
    if claims_synced && matches!(presence, Presence::Absent) && is_certain(&freshness) {
        draft.add_finding(written_secret_missing(state, branch, &secret_key));
    }
    let mut node = NodeDraft::new(secret_key.clone(), reason, freshness);
    if let Presence::Undecoded { api_version } = presence {
        node.undecoded_version = api_version.map(str::to_string);
    }
    draft.add_node(node);
    draft.add_edge(EdgeDraft::plain(start, &secret_key, Code::EdgeWrites));
}

/// The warning of a Secret that the ExternalSecret should write and that is proven
/// absent. The track goes from the Secret (cause) to the ExternalSecret (start).
fn written_secret_missing(
    state: &State,
    branch: &EsoBranch<'_>,
    secret_key: &ObjectKey,
) -> Finding {
    let mut fixes = branch.fixes(None);
    if fixes.is_empty() {
        fixes.push(fix(Code::FixCreateSecret, &object_params(secret_key)));
    }
    Finding {
        rule: Code::RuleSecretMissing,
        severity: TrackSeverity::Warning,
        certainty: scope_certainty(state, &branch.key),
        blamed: secret_key.clone(),
        params: Params::new(),
        path: vec![secret_key.clone(), branch.key.clone()],
        fixes,
    }
}
