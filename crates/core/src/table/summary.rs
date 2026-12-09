//! KPIs and segments of the ESO view, computed from the current state.
//!
//! - KPIs: failing (count, and since when for the oldest failure), synced (n / total),
//!   oldest successful sync (age and name), stores in error, and the number of stores
//!   (SecretStores and ClusterSecretStores) for the subtitle of the view.
//! - Segments of the "ExternalSecrets state" bar: failing (`Ready=False`), late
//!   (`Ready=True` and now minus `refreshTime` above twice `refreshInterval`), synced
//!   (otherwise), unknown (no status). A stale Secret falls in failing,
//!   since its ExternalSecret is `Ready=False`.

use kd_api::charts::{EsoKpis, EsoSegments, OldestSuccess};
use kd_api::rows::EsoSyncState;
use kd_api::{ObjectKey, UnixMillis};

use super::build::failing_since;
use crate::model::{ExternalSecret, State, sync_state};

/// The KPIs of the ESO view from the current state.
pub fn eso_kpis(state: &State, now: UnixMillis) -> EsoKpis {
    let mut kpis = EsoKpis::default();
    for (key, external_secret) in &state.external_secrets {
        kpis.total = kpis.total.saturating_add(1);
        match sync_state(external_secret, now) {
            EsoSyncState::Failing => {
                kpis.failing = kpis.failing.saturating_add(1);
                kpis.failing_since = earliest(kpis.failing_since, failing_since(external_secret));
            }
            EsoSyncState::Synced => kpis.synced = kpis.synced.saturating_add(1),
            EsoSyncState::Late | EsoSyncState::Unknown => {}
        }
        kpis.oldest_success = older_success(kpis.oldest_success, key, external_secret);
    }
    kpis.stores_in_error = count_u32(
        state
            .secret_stores
            .values()
            .filter(|store| store.is_failing())
            .count(),
    );
    kpis.stores_total = count_u32(state.secret_stores.len());
    kpis
}

/// The segments of the "ExternalSecrets state" bar from the current state.
pub fn eso_segments(state: &State, now: UnixMillis) -> EsoSegments {
    let mut segments = EsoSegments::default();
    for external_secret in state.external_secrets.values() {
        let counter = match sync_state(external_secret, now) {
            EsoSyncState::Failing => &mut segments.failing,
            EsoSyncState::Late => &mut segments.late,
            EsoSyncState::Synced => &mut segments.synced,
            EsoSyncState::Unknown => &mut segments.unknown,
        };
        *counter = counter.saturating_add(1);
    }
    segments
}

/// The earliest of two optional times.
fn earliest(known: Option<UnixMillis>, candidate: Option<UnixMillis>) -> Option<UnixMillis> {
    match (known, candidate) {
        (Some(known), Some(candidate)) => Some(known.min(candidate)),
        (known, None) => known,
        (None, candidate) => candidate,
    }
}

/// Keeps the oldest successful sync. On a tie the first one (in key order) stays.
fn older_success(
    known: Option<OldestSuccess>,
    key: &ObjectKey,
    external_secret: &ExternalSecret,
) -> Option<OldestSuccess> {
    let Some(at) = external_secret.status.refresh_time else {
        return known;
    };
    match known {
        Some(oldest) if oldest.at <= at => Some(oldest),
        _ => Some(OldestSuccess {
            key: key.clone(),
            at,
        }),
    }
}

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_state_has_empty_summary() {
        let state = State::new();
        assert_eq!(eso_kpis(&state, 0), EsoKpis::default());
        assert_eq!(eso_segments(&state, 0), EsoSegments::default());
    }

    #[test]
    fn earliest_ignores_missing_times() {
        assert_eq!(earliest(None, None), None);
        assert_eq!(earliest(Some(5), None), Some(5));
        assert_eq!(earliest(None, Some(7)), Some(7));
        assert_eq!(earliest(Some(5), Some(3)), Some(3));
    }
}
