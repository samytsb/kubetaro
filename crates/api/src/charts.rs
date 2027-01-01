//! Data of the ESO view: the KPIs, the state bar and the 24 h history of each
//! ExternalSecret.

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::time::{DurationMillis, UnixMillis};

/// Hours of [`EsoHistory`]: the "24 h" column of the ESO table.
pub const ESO_HISTORY_HOURS: usize = 24;

/// One hour.
pub const ESO_HISTORY_HOUR_MS: DurationMillis = 60 * 60 * 1_000;

/// The KPIs of the ESO view, computed from the current snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EsoKpis {
    /// Number of failing ExternalSecrets (`Ready=False`).
    pub failing: u32,
    /// Since when the oldest failing ExternalSecret fails.
    pub failing_since: Option<UnixMillis>,
    /// Number of synced ExternalSecrets.
    pub synced: u32,
    /// Total number of ExternalSecrets.
    pub total: u32,
    /// The ExternalSecret whose last successful sync is the oldest.
    pub oldest_success: Option<OldestSuccess>,
    /// Number of SecretStores and ClusterSecretStores with `Ready=False`.
    pub stores_in_error: u32,
    /// Number of SecretStores and ClusterSecretStores, for the ESO subtitle
    /// ("64 ExternalSecrets et 3 stores sur prod-eu-west"). Added after the first
    /// release of the type: missing in old JSON (read as 0) and left out when 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stores_total: u32,
}

/// Whether a count is 0 (serde: counts added later are left out when empty).
fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// The ExternalSecret with the oldest successful sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldestSuccess {
    /// Which ExternalSecret.
    pub key: ObjectKey,
    /// Its `status.refreshTime`.
    pub at: UnixMillis,
}

/// The counts of the "ExternalSecrets state" bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EsoSegments {
    /// `Ready=False`.
    pub failing: u32,
    /// `Ready=True` but late.
    pub late: u32,
    /// Synced.
    pub synced: u32,
    /// No status.
    pub unknown: u32,
}

/// The last 24 hours of every ExternalSecret, for the "24 h" column of the ESO table.
///
/// Read from the change journal of the partition and from the current objects:
/// - a successful sync is a new `status.refreshTime` (counted in the hour of that time,
///   also when the app was closed then: the cluster gives the time);
/// - a failure is a `Ready=False` interval, from its `lastTransitionTime` to the next
///   transition of `Ready` (the Warning Events are never counted: their `count` and
///   `series` merge occurrences);
/// - [`EsoHistory::covered_ms`] says how long the app observed each hour: 0 is a period
///   when nothing was counted (drawn hatched, "rien de compté").
///
/// The core sends it with [`crate::Event::EsoHistoryUpdated`] once per minute when it
/// changed. Times and counts only: no name but the keys of the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EsoHistory {
    /// When it was computed. The last hour holds it: it is partial.
    pub at: UnixMillis,
    /// Start of the first hour, aligned on the UTC hour; hour `i` starts
    /// `i` × [`ESO_HISTORY_HOUR_MS`] later.
    pub first_hour: UnixMillis,
    /// How long the app observed each hour ([`ESO_HISTORY_HOURS`] values, oldest first).
    pub covered_ms: Vec<DurationMillis>,
    /// Start of the local history of the partition (the first launch shows "Collecte
    /// depuis HH:MM" rather than hours hatched as closed); `None` before the first minute.
    pub collecting_since: Option<UnixMillis>,
    /// One row per ExternalSecret of the state, in key order.
    pub rows: Vec<EsoHistoryRow>,
}

impl EsoHistory {
    /// The start of hour `index`.
    pub fn hour_start(&self, index: usize) -> UnixMillis {
        self.first_hour + index as DurationMillis * ESO_HISTORY_HOUR_MS
    }

    /// The row of `key`, if any (rows are in key order).
    pub fn row(&self, key: &ObjectKey) -> Option<&EsoHistoryRow> {
        self.rows
            .binary_search_by(|row| row.key.cmp(key))
            .ok()
            .map(|index| &self.rows[index])
    }
}

/// The 24 hours of one ExternalSecret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EsoHistoryRow {
    /// The ExternalSecret.
    pub key: ObjectKey,
    /// Its hours, oldest first ([`ESO_HISTORY_HOURS`] values).
    pub hours: Vec<EsoHour>,
}

/// One hour of one ExternalSecret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EsoHour {
    /// Successful syncs (new `refreshTime` values in the hour).
    pub succeeded: u32,
    /// Time spent with `Ready=False` in the hour.
    pub failing_ms: DurationMillis,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_total_is_optional_on_both_sides() {
        let old = r#"{"failing":1,"failing_since":null,"synced":2,"total":3,
            "oldest_success":null,"stores_in_error":1}"#;
        let kpis: EsoKpis = serde_json::from_str(old).unwrap();
        assert_eq!(kpis.stores_total, 0);
        let json = serde_json::to_value(&kpis).unwrap();
        assert!(json.get("stores_total").is_none());
        let with_stores = EsoKpis {
            stores_total: 3,
            ..kpis
        };
        let json = serde_json::to_value(&with_stores).unwrap();
        assert_eq!(json["stores_total"], serde_json::json!(3));
    }

    #[test]
    fn rows_are_found_by_key() {
        use crate::key::Kind;
        let key = |name: &str| ObjectKey::namespaced(Kind::ExternalSecret, "apps", name);
        let history = EsoHistory {
            first_hour: 3_600_000,
            rows: ["a", "b", "c"]
                .into_iter()
                .map(|name| EsoHistoryRow {
                    key: key(name),
                    hours: vec![EsoHour::default(); ESO_HISTORY_HOURS],
                })
                .collect(),
            ..EsoHistory::default()
        };
        assert_eq!(history.row(&key("b")).map(|row| &row.key), Some(&key("b")));
        assert!(history.row(&key("z")).is_none());
        assert_eq!(history.hour_start(2), 3 * ESO_HISTORY_HOUR_MS);
    }
}
