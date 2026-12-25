//! Allowlist projections of ExternalSecret, SecretStore and ClusterSecretStore.
//!
//! Kept: provider type (name only), references, conditions, `refreshInterval` and
//! `refreshTime`, `data[].secretKey`, `remoteRef.key`, `sourceRef`, and presence flags for
//! `template` and `dataFrom`. Never kept: any provider configuration value, any template
//! body. ESO enums accept unknown values (`Other`).

use kd_api::UnixMillis;
use kd_api::rows::EsoSyncState;
use serde::{Deserialize, Serialize};

use super::condition::{Condition, ConditionStatus, find_condition};
use super::interner::Sym;
use super::meta::Meta;

/// ESO default `refreshInterval` when the field is absent (1 hour).
pub const ESO_DEFAULT_REFRESH_INTERVAL_MS: i64 = 3_600_000;

/// The ESO API version an object was decoded from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EsoVersion {
    /// `external-secrets.io/v1`.
    #[default]
    #[serde(rename = "v1")]
    V1,
    /// `external-secrets.io/v1beta1`.
    #[serde(rename = "v1beta1")]
    V1beta1,
    /// Any other version.
    #[serde(untagged)]
    Other(Sym),
}

/// The `kind` of a store reference.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StoreKind {
    /// `SecretStore` (the ESO default).
    #[default]
    SecretStore,
    /// `ClusterSecretStore`.
    ClusterSecretStore,
    /// Any other value.
    #[serde(untagged)]
    Other(Sym),
}

impl StoreKind {
    /// The kind as ESO writes it.
    pub fn as_str(&self) -> &str {
        match self {
            StoreKind::SecretStore => "SecretStore",
            StoreKind::ClusterSecretStore => "ClusterSecretStore",
            StoreKind::Other(text) => text.as_str(),
        }
    }
}

/// `spec.secretStoreRef`, or the `storeRef` of a `sourceRef`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StoreRef {
    /// Kind of the store.
    pub kind: StoreKind,
    /// Name of the store.
    pub name: Sym,
}

/// `spec.target.creationPolicy`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CreationPolicy {
    /// `Owner` (the ESO default): the Secret has an ownerReference to the ExternalSecret.
    #[default]
    Owner,
    /// `Merge`: matched by name.
    Merge,
    /// `Orphan`: matched by name.
    Orphan,
    /// `None`: no edge ExternalSecret to Secret, "Secret not managed by ESO".
    None,
    /// Any other value.
    #[serde(untagged)]
    Other(Sym),
}

/// `spec.target`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecretTarget {
    /// `spec.target.name`; `None` means the name of the ExternalSecret.
    pub name: Option<Sym>,
    /// `spec.target.creationPolicy`.
    pub creation_policy: CreationPolicy,
}

/// A `generatorRef`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeneratorRef {
    /// Kind of the generator.
    pub kind: Sym,
    /// Name of the generator.
    pub name: Sym,
}

/// A `sourceRef` of one `data[]` or `dataFrom[]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourceRef {
    /// `sourceRef.storeRef`.
    pub store_ref: Option<StoreRef>,
    /// `sourceRef.generatorRef`.
    pub generator_ref: Option<GeneratorRef>,
}

/// One `spec.data[]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DataEntry {
    /// `secretKey`: the key written in the Secret.
    pub secret_key: Sym,
    /// `remoteRef.key`: the key read in the provider (a path, never a value).
    pub remote_key: Option<Sym>,
    /// `sourceRef`, when the entry uses its own store or a generator.
    pub source_ref: Option<SourceRef>,
}

/// One `spec.dataFrom[]` entry: only its `sourceRef` is kept.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DataFromEntry {
    /// `sourceRef`, when the entry uses its own store or a generator.
    pub source_ref: Option<SourceRef>,
}

/// `status` of an ExternalSecret.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExternalSecretStatus {
    /// `status.conditions` (`Ready`).
    pub conditions: Vec<Condition>,
    /// `status.refreshTime`: the last successful sync. `None` shows "never".
    pub refresh_time: Option<UnixMillis>,
    /// `status.binding.name`: the Secret ESO writes.
    pub binding_name: Option<Sym>,
}

/// The ExternalSecret projection.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExternalSecret {
    /// Metadata.
    pub meta: Meta,
    /// API version decoded.
    pub version: EsoVersion,
    /// `spec.secretStoreRef`. An empty name means "no main store": ESO allows leaving
    /// `spec.secretStoreRef` out when every `data[]` and `dataFrom[]` entry names its own
    /// store or generator in its `sourceRef`. Read it with [`ExternalSecret::main_store`].
    pub store_ref: StoreRef,
    /// `spec.target`.
    pub target: SecretTarget,
    /// `spec.refreshInterval` in milliseconds; `Some(0)` means no periodic refresh,
    /// `None` means the ESO default ([`ESO_DEFAULT_REFRESH_INTERVAL_MS`]).
    pub refresh_interval_ms: Option<i64>,
    /// `spec.data[]`.
    pub data: Vec<DataEntry>,
    /// `spec.dataFrom[]`.
    pub data_from: Vec<DataFromEntry>,
    /// `spec.target.template` is present (its body is never kept).
    pub has_template: bool,
    /// `status`.
    pub status: ExternalSecretStatus,
}

impl ExternalSecret {
    /// `spec.secretStoreRef`, `None` when the ExternalSecret has no main store (every
    /// entry names its own store or generator).
    pub fn main_store(&self) -> Option<&StoreRef> {
        if self.store_ref.name.is_empty() {
            None
        } else {
            Some(&self.store_ref)
        }
    }

    /// The name of the Secret it writes: `spec.target.name`, or its own name.
    pub fn target_secret_name(&self) -> &Sym {
        self.target.name.as_ref().unwrap_or(&self.meta.name)
    }

    /// The `Ready` condition, if any.
    pub fn ready_condition(&self) -> Option<&Condition> {
        find_condition(&self.status.conditions, "Ready")
    }

    /// Whether `spec.data[].secretKey` maps this key.
    pub fn maps_key(&self, key: &str) -> bool {
        self.data
            .iter()
            .any(|entry| entry.secret_key.as_str() == key)
    }

    /// The expected refresh interval, `None` when there is no expected cadence.
    pub fn expected_interval_ms(&self) -> Option<i64> {
        match self.refresh_interval_ms {
            Some(0) => None,
            Some(interval) => Some(interval),
            None => Some(ESO_DEFAULT_REFRESH_INTERVAL_MS),
        }
    }
}

/// The sync state of an ExternalSecret at `now`.
pub fn sync_state(external_secret: &ExternalSecret, now: UnixMillis) -> EsoSyncState {
    let Some(ready) = external_secret.ready_condition() else {
        return EsoSyncState::Unknown;
    };
    match ready.status {
        ConditionStatus::False => EsoSyncState::Failing,
        ConditionStatus::True => {
            let late = match (
                external_secret.status.refresh_time,
                external_secret.expected_interval_ms(),
            ) {
                (Some(refreshed), Some(interval)) => now - refreshed > 2 * interval,
                _ => false,
            };
            if late {
                EsoSyncState::Late
            } else {
                EsoSyncState::Synced
            }
        }
        _ => EsoSyncState::Unknown,
    }
}

/// Whether a store is namespaced or cluster-scoped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreScope {
    /// A SecretStore.
    #[default]
    Namespaced,
    /// A ClusterSecretStore.
    Cluster,
}

/// The SecretStore or ClusterSecretStore projection.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecretStore {
    /// Metadata (`namespace: None` for a ClusterSecretStore).
    pub meta: Meta,
    /// API version decoded.
    pub version: EsoVersion,
    /// SecretStore or ClusterSecretStore.
    pub scope: StoreScope,
    /// Name of the provider (the single key under `spec.provider`, for example `aws`,
    /// `vault`, `fake`). Its configuration is never decoded.
    pub provider: Option<Sym>,
    /// `status.conditions` (`Ready`).
    pub conditions: Vec<Condition>,
}

impl SecretStore {
    /// The `Ready` condition, if any.
    pub fn ready_condition(&self) -> Option<&Condition> {
        find_condition(&self.conditions, "Ready")
    }

    /// Whether the `Ready` condition is `False`.
    pub fn is_failing(&self) -> bool {
        find_condition(&self.conditions, "Ready")
            .is_some_and(|condition| condition.status == ConditionStatus::False)
    }

    /// The key kind of this store.
    pub fn kind(&self) -> kd_api::Kind {
        match self.scope {
            StoreScope::Namespaced => kd_api::Kind::SecretStore,
            StoreScope::Cluster => kd_api::Kind::ClusterSecretStore,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_ready(status: ConditionStatus, refresh_time: Option<i64>) -> ExternalSecret {
        ExternalSecret {
            status: ExternalSecretStatus {
                conditions: vec![Condition {
                    condition_type: Sym::new("Ready"),
                    status,
                    ..Condition::default()
                }],
                refresh_time,
                binding_name: None,
            },
            ..ExternalSecret::default()
        }
    }

    #[test]
    fn sync_state_follows_ds7() {
        let hour = ESO_DEFAULT_REFRESH_INTERVAL_MS;
        assert_eq!(
            sync_state(&ExternalSecret::default(), 0),
            EsoSyncState::Unknown
        );
        assert_eq!(
            sync_state(&with_ready(ConditionStatus::False, None), 0),
            EsoSyncState::Failing
        );
        let fresh = with_ready(ConditionStatus::True, Some(0));
        assert_eq!(sync_state(&fresh, hour), EsoSyncState::Synced);
        assert_eq!(sync_state(&fresh, 3 * hour), EsoSyncState::Late);
        let mut no_cadence = fresh.clone();
        no_cadence.refresh_interval_ms = Some(0);
        assert_eq!(sync_state(&no_cadence, 30 * hour), EsoSyncState::Synced);
    }
}
