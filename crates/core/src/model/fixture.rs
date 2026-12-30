//! Model-level fixtures: a whole [`State`] written in YAML or JSON with the serde form of
//! the model types. Used by the chain, table, store and engine tests, which must not need
//! the decoders.
//!
//! ```yaml
//! now: 1731571200000
//! pods:
//!   - meta: {name: api-0, namespace: payments}
//!     containers:
//!       - name: api
//!         env_key_refs: [{kind: secret, name: db, key: password}]
//!     container_statuses:
//!       - name: api
//!         state: {waiting: {reason: CreateContainerConfigError, message: "couldn't find key password in Secret payments/db"}}
//! secrets:
//!   - meta: {name: db, namespace: payments}
//!     keys: {known: [user]}
//! freshness:
//!   - {kind: Secret, namespace: payments, freshness: {state: live}}
//! ```

use kd_api::{Freshness, Kind, Scope, UnixMillis};
use serde::{Deserialize, Serialize};

use super::eso::{ExternalSecret, SecretStore};
use super::event::EventCompact;
use super::pod::Pod;
use super::secret::{ConfigMapMeta, SecretMeta};
use super::state::State;
use super::undecoded::Undecoded;

/// The freshness of one scope, in a fixture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreshnessEntry {
    /// Kind of the source.
    pub kind: Kind,
    /// Namespace of a per-namespace source, absent for a cluster-wide source.
    #[serde(default)]
    pub namespace: Option<String>,
    /// Its freshness.
    pub freshness: Freshness,
}

/// A whole state in serde form. Every list may be omitted.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StateFixture {
    /// The "now" of the fixture, for computations that depend on time.
    pub now: UnixMillis,
    /// Pods.
    pub pods: Vec<Pod>,
    /// ExternalSecrets.
    pub external_secrets: Vec<ExternalSecret>,
    /// SecretStores and ClusterSecretStores (`scope: cluster`).
    pub secret_stores: Vec<SecretStore>,
    /// Secrets.
    pub secrets: Vec<SecretMeta>,
    /// ConfigMaps.
    pub config_maps: Vec<ConfigMapMeta>,
    /// Events.
    pub events: Vec<EventCompact>,
    /// Freshness per scope; scopes not listed are untracked.
    pub freshness: Vec<FreshnessEntry>,
    /// Undecoded objects.
    pub undecoded: Vec<Undecoded>,
    /// The kinds the cluster does not serve.
    pub unserved: Vec<Kind>,
}

impl StateFixture {
    /// Builds the [`State`] described by the fixture.
    pub fn into_state(self) -> State {
        let mut state = State::new();
        for pod in self.pods {
            state.upsert_pod(pod);
        }
        for external_secret in self.external_secrets {
            state.upsert_external_secret(external_secret);
        }
        for store in self.secret_stores {
            state.upsert_secret_store(store);
        }
        for secret in self.secrets {
            state.upsert_secret(secret);
        }
        for config_map in self.config_maps {
            state.upsert_config_map(config_map);
        }
        for event in self.events {
            state.upsert_event(event);
        }
        for entry in self.freshness {
            let scope = Scope {
                kind: entry.kind,
                namespace: entry.namespace,
            };
            state.set_freshness(scope, entry.freshness);
        }
        for undecoded in self.undecoded {
            state.record_undecoded(undecoded);
        }
        state.unserved.extend(self.unserved);
        state
    }
}
