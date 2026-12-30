//! Looking up one object in the state, with the freshness and certainty of what was found.

use std::collections::BTreeMap;

use kd_api::chain::Certainty;
use kd_api::freshness::AbsenceProof;
use kd_api::{Freshness, Kind, ObjectKey, Scope, UnixMillis};

use crate::model::State;

/// What the state says about one object the chain looked up.
#[derive(Debug)]
pub(crate) enum Presence<'a, T> {
    /// The object is in the state.
    Present(&'a T),
    /// The object is not in the state.
    Absent,
    /// Reading the object was refused (403): the node is inferred from its referrer.
    Forbidden,
    /// The object exists but could not be decoded ("undecoded (vX)").
    Undecoded {
        /// `apiVersion` of the undecoded object, if it could be read.
        api_version: Option<&'a str>,
    },
}

impl<T> Presence<'_, T> {
    /// The object, when it is present.
    pub fn object(&self) -> Option<&T> {
        match self {
            Presence::Present(object) => Some(object),
            _ => None,
        }
    }
}

/// Looks up `key` in `objects`, the map of its kind in `state`.
pub(crate) fn lookup<'a, T>(
    state: &'a State,
    objects: &'a BTreeMap<ObjectKey, T>,
    key: &ObjectKey,
) -> Presence<'a, T> {
    if let Some(object) = objects.get(key) {
        return Presence::Present(object);
    }
    let scope_freshness = state.freshness_for(key.kind, key.namespace.as_deref());
    if matches!(scope_freshness, Freshness::Forbidden { .. }) {
        return Presence::Forbidden;
    }
    match undecoded_version(state, key) {
        Some(api_version) => Presence::Undecoded { api_version },
        None => Presence::Absent,
    }
}

/// The `apiVersion` of an undecoded record with the name of `key`, if there is one.
/// `Some(None)` means an undecoded record without a readable `apiVersion`.
fn undecoded_version<'a>(state: &'a State, key: &ObjectKey) -> Option<Option<&'a str>> {
    let scope = Scope {
        kind: key.kind,
        namespace: key.namespace.clone(),
    };
    let records = state.undecoded.get(&scope)?;
    records
        .iter()
        .filter(|record| record.name.as_deref() == Some(key.name.as_str()))
        .map(|record| record.api_version.as_deref())
        .min()
}

/// The freshness of a node for `key`, from the freshness of its source scope.
pub(crate) fn node_freshness<T>(
    state: &State,
    key: &ObjectKey,
    presence: &Presence<'_, T>,
    now: UnixMillis,
) -> Freshness {
    let scope_freshness = state.freshness_for(key.kind, key.namespace.as_deref());
    match presence {
        Presence::Present(_) | Presence::Undecoded { .. } => present_freshness(scope_freshness),
        Presence::Forbidden => scope_freshness,
        Presence::Absent => absent_freshness(key.kind, scope_freshness, now),
    }
}

/// The freshness of an object found in a scope.
///
/// A scope whose freshness is an absence proof is a scope known through targeted
/// metadata GETs: the objects found there were read live.
pub(crate) fn present_freshness(scope_freshness: Freshness) -> Freshness {
    match scope_freshness {
        Freshness::Absent {
            proof: AbsenceProof::Get { .. } | AbsenceProof::LiveList { .. },
        } => Freshness::Live,
        Freshness::Absent {
            proof: AbsenceProof::CachedList { list_at },
        } => Freshness::Cache { at: list_at },
        Freshness::AbsentUnconfirmed {
            list_at: Some(list_at),
        } => Freshness::Cache { at: list_at },
        Freshness::AbsentUnconfirmed { list_at: None } => Freshness::Untracked,
        other => other,
    }
}

/// The freshness of an object missing from a scope.
///
/// A live list or a targeted GET 404 proves the absence. Without such a proof, a
/// missing Secret or ConfigMap shows "absent ?" ([`Freshness::AbsentUnconfirmed`]):
/// from a cached list, a possibly stale watch, or no source at all (the targeted GET is
/// not done yet). Any other kind shows "absent (404) · cache HH:MM" on a cached list, and
/// stays "not tracked" without a source.
pub(crate) fn absent_freshness(
    kind: Kind,
    scope_freshness: Freshness,
    now: UnixMillis,
) -> Freshness {
    if matches!(kind, Kind::Secret | Kind::ConfigMap) {
        return unconfirmed_absence(scope_freshness, now);
    }
    match scope_freshness {
        Freshness::Live => Freshness::Absent {
            proof: AbsenceProof::LiveList { at: now },
        },
        Freshness::Cache { at: list_at }
        | Freshness::PossiblyStale {
            last_proof: list_at,
        } => Freshness::Absent {
            proof: AbsenceProof::CachedList { list_at },
        },
        other => other,
    }
}

/// The freshness of a Secret or a ConfigMap missing from a scope: "absent (404)" only
/// with a proof (live list, targeted GET), else "absent ?".
fn unconfirmed_absence(scope_freshness: Freshness, now: UnixMillis) -> Freshness {
    match scope_freshness {
        Freshness::Live => Freshness::Absent {
            proof: AbsenceProof::LiveList { at: now },
        },
        Freshness::Absent {
            proof: AbsenceProof::CachedList { list_at },
        }
        | Freshness::Cache { at: list_at }
        | Freshness::PossiblyStale {
            last_proof: list_at,
        } => Freshness::AbsentUnconfirmed {
            list_at: Some(list_at),
        },
        Freshness::Untracked => Freshness::AbsentUnconfirmed { list_at: None },
        other => other,
    }
}

/// Whether data with this freshness proves what it shows: live data, or an absence
/// proven by a live list or a targeted GET.
pub(crate) fn is_certain(freshness: &Freshness) -> bool {
    matches!(
        freshness,
        Freshness::Live
            | Freshness::Absent {
                proof: AbsenceProof::Get { .. } | AbsenceProof::LiveList { .. }
            }
    )
}

/// How sure a verdict is, the surest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Sureness {
    /// What it rests on proves it.
    Certain,
    /// What it rests on proved it when it was read, a while ago.
    Dated,
    /// Nothing ever proved it.
    Probable,
}

impl Sureness {
    /// What the document says of it: only a proof that still holds is certain.
    pub fn certainty(self) -> Certainty {
        match self {
            Sureness::Certain => Certainty::Certain,
            Sureness::Dated | Sureness::Probable => Certainty::Probable,
        }
    }
}

/// How sure data with this freshness is.
pub(crate) fn sureness_of(freshness: &Freshness) -> Sureness {
    if is_certain(freshness) {
        Sureness::Certain
    } else if freshness.dated_at().is_some() {
        Sureness::Dated
    } else {
        Sureness::Probable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absence_follows_the_scope_freshness() {
        assert_eq!(
            absent_freshness(Kind::Secret, Freshness::Live, 9),
            Freshness::Absent {
                proof: AbsenceProof::LiveList { at: 9 }
            }
        );
        assert_eq!(
            absent_freshness(Kind::Secret, Freshness::Cache { at: 5 }, 9),
            Freshness::AbsentUnconfirmed { list_at: Some(5) }
        );
        assert_eq!(
            absent_freshness(Kind::SecretStore, Freshness::Cache { at: 5 }, 9),
            Freshness::Absent {
                proof: AbsenceProof::CachedList { list_at: 5 }
            }
        );
        assert_eq!(
            absent_freshness(Kind::Secret, Freshness::Untracked, 9),
            Freshness::AbsentUnconfirmed { list_at: None }
        );
        assert_eq!(
            absent_freshness(Kind::SecretStore, Freshness::Untracked, 9),
            Freshness::Untracked
        );
    }

    #[test]
    fn only_a_proof_makes_a_secret_absent() {
        let cached_list = Freshness::Absent {
            proof: AbsenceProof::CachedList { list_at: 5 },
        };
        assert_eq!(
            absent_freshness(Kind::ConfigMap, cached_list.clone(), 9),
            Freshness::AbsentUnconfirmed { list_at: Some(5) }
        );
        assert_eq!(
            absent_freshness(Kind::SecretStore, cached_list.clone(), 9),
            cached_list
        );
        let verified = Freshness::Absent {
            proof: AbsenceProof::Get { verified_at: 3 },
        };
        assert_eq!(
            absent_freshness(Kind::Secret, verified.clone(), 9),
            verified
        );
        assert_eq!(
            absent_freshness(Kind::Secret, Freshness::PossiblyStale { last_proof: 4 }, 9),
            Freshness::AbsentUnconfirmed { list_at: Some(4) }
        );
    }

    #[test]
    fn a_targeted_get_proves_an_absence() {
        let verified = Freshness::Absent {
            proof: AbsenceProof::Get { verified_at: 3 },
        };
        assert!(is_certain(&verified));
        assert_eq!(present_freshness(verified), Freshness::Live);
        assert!(!is_certain(&Freshness::AbsentUnconfirmed { list_at: None }));
    }
}
