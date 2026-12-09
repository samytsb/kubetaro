//! Freshness of a piece of data.

use serde::{Deserialize, Serialize};

use crate::time::UnixMillis;

/// How fresh a piece of data is, or why it is missing.
///
/// Carried by every chain node, every table section and every data source scope.
/// The JSON form is internally tagged: `{"state": "cache", "at": 1731571200000}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Freshness {
    /// The watch is live: its initial list completed and it shows signs of life.
    Live,
    /// Read from the local snapshot, taken at `at`; the watch has not finished its list yet.
    Cache {
        /// When the cached state was observed.
        at: UnixMillis,
    },
    /// The watch errored or showed no sign of life for 3 minutes (or the system woke up).
    PossiblyStale {
        /// Wall-clock time of the last proof of life (event, bookmark or resumed watch).
        last_proof: UnixMillis,
    },
    /// Reading was refused with a 403. The node is inferred from what references it.
    Forbidden {
        /// When the refusal was observed.
        at: UnixMillis,
    },
    /// The object does not exist, and this is proven (404 of a targeted GET, or absent from
    /// the list of a live watch).
    Absent {
        /// What proves the absence.
        proof: AbsenceProof,
    },
    /// The object was not found, but no live watch covers its namespace: shown as
    /// "absent ?" and never as a certain verdict.
    AbsentUnconfirmed {
        /// When the list that does not contain the object was taken, if known.
        list_at: Option<UnixMillis>,
    },
    /// No data source covers this kind in this namespace (namespace cap, not watched).
    /// Shown as "not tracked", never as "absent ?".
    Untracked,
}

/// The evidence that an object is absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum AbsenceProof {
    /// A targeted metadata GET answered 404 at `verified_at`.
    Get {
        /// When the GET answered 404.
        verified_at: UnixMillis,
    },
    /// The object is missing from the list of a live watch.
    LiveList {
        /// When the absence was observed.
        at: UnixMillis,
    },
    /// The object is missing from a cached list taken at `list_at` ("absent (404) · cache HH:MM").
    CachedList {
        /// When the cached list was taken.
        list_at: UnixMillis,
    },
}

impl Freshness {
    /// Whether this freshness is [`Freshness::Live`].
    pub fn is_live(&self) -> bool {
        matches!(self, Freshness::Live)
    }

    /// The time that dates this data for the chain global label:
    /// the snapshot time of cached data, the last proof of life of possibly stale data,
    /// the list time of an absence seen in a cached list. `None` for live data.
    pub fn dated_at(&self) -> Option<UnixMillis> {
        match self {
            Freshness::Cache { at } => Some(*at),
            Freshness::PossiblyStale { last_proof } => Some(*last_proof),
            Freshness::Absent {
                proof: AbsenceProof::CachedList { list_at },
            } => Some(*list_at),
            Freshness::AbsentUnconfirmed { list_at } => *list_at,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_form_is_internally_tagged() {
        let json = serde_json::to_string(&Freshness::Cache { at: 5 }).unwrap();
        assert_eq!(json, r#"{"state":"cache","at":5}"#);
        let json = serde_json::to_string(&Freshness::Absent {
            proof: AbsenceProof::Get { verified_at: 7 },
        })
        .unwrap();
        assert_eq!(
            json,
            r#"{"state":"absent","proof":{"source":"get","verified_at":7}}"#
        );
    }

    #[test]
    fn dated_at_uses_the_oldest_meaningful_time() {
        assert_eq!(Freshness::Live.dated_at(), None);
        assert_eq!(
            Freshness::PossiblyStale { last_proof: 3 }.dated_at(),
            Some(3)
        );
    }
}
