//! The parts of [`crate::HostStatus`] read from the engine state by the live engine
//! loop. Private: it reads kd-core types.

use kd_api::{Kind, ObjectKey};
use kd_core::model::State;

use crate::host::{KindCount, ScopeState};

/// The number of objects of each kind held by `state`, in [`Kind::ALL`] order, without
/// the kinds that are never watched (owners).
pub(crate) fn object_counts(state: &State) -> Vec<KindCount> {
    Kind::ALL
        .iter()
        .copied()
        .filter(|kind| *kind != Kind::Owner)
        .map(|kind| KindCount {
            kind,
            objects: count_of(state, kind),
            undecoded: state
                .undecoded
                .iter()
                .filter(|(scope, _)| scope.kind == kind)
                .map(|(_, records)| records.len())
                .sum(),
        })
        .collect()
}

/// The number of decoded objects of `kind` in `state`.
fn count_of(state: &State, kind: Kind) -> usize {
    let of_kind = |key: &&ObjectKey| key.kind == kind;
    match kind {
        Kind::Pod => state.pods.len(),
        Kind::ExternalSecret => state.external_secrets.len(),
        Kind::SecretStore | Kind::ClusterSecretStore => {
            state.secret_stores.keys().filter(of_kind).count()
        }
        Kind::Secret => state.secrets.len(),
        Kind::ConfigMap => state.config_maps.len(),
        Kind::Event => state.events.len(),
        Kind::Owner | Kind::Resource(_) => 0,
    }
}

/// The freshness of every scope of `state`, in scope order.
pub(crate) fn scope_states(state: &State) -> Vec<ScopeState> {
    state
        .freshness
        .iter()
        .map(|(scope, freshness)| ScopeState {
            kind: scope.kind,
            namespace: scope.namespace.clone(),
            freshness: freshness.clone(),
        })
        .collect()
}

/// The number of objects of `state` that belong to the scope of a list of `kind` in
/// `namespace` (`None`: every namespace): the "~50 000" of the progress header when a
/// list starts over a cached state.
pub(crate) fn cached_count(state: &State, kind: Kind, namespace: Option<&str>) -> usize {
    let in_scope = |key: &ObjectKey| {
        key.kind == kind
            && namespace.is_none_or(|namespace| key.namespace.as_deref() == Some(namespace))
    };
    match kind {
        Kind::Pod => state.pods.keys().filter(|key| in_scope(key)).count(),
        Kind::ExternalSecret => state
            .external_secrets
            .keys()
            .filter(|key| in_scope(key))
            .count(),
        Kind::SecretStore | Kind::ClusterSecretStore => state
            .secret_stores
            .keys()
            .filter(|key| in_scope(key))
            .count(),
        Kind::Secret => state.secrets.keys().filter(|key| in_scope(key)).count(),
        Kind::ConfigMap => state.config_maps.keys().filter(|key| in_scope(key)).count(),
        Kind::Event => state.events.keys().filter(|key| in_scope(key)).count(),
        Kind::Owner | Kind::Resource(_) => 0,
    }
}
