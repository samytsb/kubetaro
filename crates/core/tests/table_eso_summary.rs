//! KPIs and segments of the ESO view built from a state fixture.

mod common;
mod table_support;

use kd_api::charts::{EsoKpis, EsoSegments};
use kd_api::rows::{EsoSyncState, Severity};
use kd_api::{Kind, ObjectKey};
use kd_core::table;
use serde::Deserialize;
use table_support::{load_state, read_cases};

/// The expected summary of a state fixture.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedSummary {
    kpis: EsoKpis,
    segments: EsoSegments,
}

#[test]
fn kpis_and_segments_match_the_fixture() {
    let (state, now) = load_state("table/eso.state.yaml");
    let expected: ExpectedSummary = read_cases("table/eso-summary.expected.yaml");
    assert_eq!(table::eso_kpis(&state, now), expected.kpis);
    assert_eq!(table::eso_segments(&state, now), expected.segments);
}

#[test]
fn segments_add_up_to_the_total() {
    let (state, now) = load_state("table/eso.state.yaml");
    let kpis = table::eso_kpis(&state, now);
    let segments = table::eso_segments(&state, now);
    let sum = segments.failing + segments.late + segments.synced + segments.unknown;
    assert_eq!(sum, kpis.total);
    assert_eq!(segments.failing, kpis.failing);
    assert_eq!(segments.synced, kpis.synced);
}

#[test]
fn a_sync_becomes_late_as_time_passes() {
    let (state, now) = load_state("table/eso.state.yaml");
    // payments/api-keys synced 1 min ago on the default 1 h cadence: late after 2 h.
    let later = now + 2 * 3_600_000;
    let segments = table::eso_segments(&state, later);
    assert!(segments.late > table::eso_segments(&state, now).late);
    let key = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "api-keys");
    let external_secret = state.external_secrets.get(&key).expect("api-keys");
    let row = table::external_secret_row(&key, external_secret, later);
    assert_eq!(row.state, EsoSyncState::Late);
    assert_eq!(row.severity, Severity::Warning);
}

#[test]
fn rows_carry_the_state_and_failing_since() {
    let (state, now) = load_state("table/eso.state.yaml");
    let rows = table::external_secret_rows(&state, now);
    let db = rows
        .iter()
        .find(|row| row.key.name == "db")
        .expect("payments/db");
    assert_eq!(db.state, EsoSyncState::Failing);
    assert_eq!(db.failing_since, Some(1_763_106_600_000));
    assert_eq!(db.last_success_at, Some(1_763_103_200_000));
    assert_eq!(db.store.kind, "SecretStore");
    assert_eq!(db.store.name, "vault");
    let no_cadence = rows
        .iter()
        .find(|row| row.key.name == "late-but-no-cadence")
        .expect("ops/late-but-no-cadence");
    assert_eq!(no_cadence.state, EsoSyncState::Synced);
    assert_eq!(no_cadence.failing_since, None);
    let never = rows
        .iter()
        .find(|row| row.key.name == "new-one")
        .expect("billing/new-one");
    assert_eq!(never.state, EsoSyncState::Unknown);
    assert_eq!(never.last_success_at, None);
}
