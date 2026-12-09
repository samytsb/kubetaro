//! The ESO bench (a `fake` store and 500 ExternalSecrets, 2 % of which ask for a missing
//! key) and the ESO side of scenario S1.
//!
//! Provider settings are stripped to the provider name and no template is written, as
//! the delta recorder requires: the generated objects hold no value the core may not
//! store.

use kd_api::UnixMillis;
use serde_json::{Map, Value, json};

use super::names::SECRET_NAMES;
use super::pods::uid;
use super::time::{DAY, HOUR, MINUTE, rfc3339};
use crate::rng::Rng;
use crate::stories::{
    MULTI_CONFIG_MAP, MULTI_SECRET, MULTI_SECRET_KEYS, S1_EXTERNAL_SECRET, S1_NAMESPACE, S1_SECRET,
    S1_SECRET_STORE, S4_KEY, S4_SECRET,
};

/// Name of the ClusterSecretStore of the bench (provider `fake`).
pub(crate) const BENCH_STORE: &str = "fake";

/// The message of a failing sync, as ESO writes it in the `Ready` condition.
const SYNC_ERROR_MESSAGE: &str = "could not get secret data from provider";

/// The sync state of a generated ExternalSecret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EsSync {
    /// `Ready=True`, last sync within the refresh interval.
    Synced {
        /// `status.refreshTime`.
        refreshed_at: UnixMillis,
    },
    /// `Ready=True`, but the last sync is older than twice the refresh interval.
    Late {
        /// `status.refreshTime`.
        refreshed_at: UnixMillis,
    },
    /// `Ready=False` with `SecretSyncedError`.
    Failing {
        /// The last successful sync.
        refreshed_at: UnixMillis,
        /// `lastTransitionTime` of `Ready=False`.
        since: UnixMillis,
    },
    /// No status yet.
    Unknown,
}

/// One generated ExternalSecret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EsModel {
    /// Namespace.
    pub(crate) namespace: String,
    /// Name; the target Secret has the same name.
    pub(crate) name: String,
    /// `spec.secretStoreRef.kind`.
    pub(crate) store_kind: &'static str,
    /// `spec.secretStoreRef.name`.
    pub(crate) store: &'static str,
    /// `spec.data[].secretKey`, in order.
    pub(crate) keys: Vec<String>,
    /// Keys present in the target Secret; `None` when the Secret does not exist.
    pub(crate) secret_keys: Option<Vec<String>>,
    /// Sync state.
    pub(crate) sync: EsSync,
    /// `creationTimestamp`.
    pub(crate) created_at: UnixMillis,
    /// Unique number (UIDs).
    pub(crate) number: u64,
}

impl EsModel {
    /// The key of `spec.data` that the target Secret lacks, if any.
    pub(crate) fn missing_key(&self) -> Option<&str> {
        let present = self.secret_keys.as_ref()?;
        self.keys
            .iter()
            .find(|key| !present.contains(key))
            .map(String::as_str)
    }
}

/// The keys of a bench Secret, by its base name.
fn bench_keys(base: &str) -> Vec<String> {
    let keys: &[&str] = match base {
        "database" => &["host", "username", "password"],
        "api-keys" => &["primary", "secondary"],
        "oauth-client" => &["client-id", "client-secret"],
        "smtp-relay" => &["username", "password"],
        "redis-auth" => &["password"],
        "s3-access" => &["access-key-id", "secret-access-key"],
        "payment-gateway" => &["merchant-id", "api-key"],
        "jwt-signing" => &["private-key", "public-key"],
        "webhook-secret" => &["token"],
        _ => &["config"],
    };
    keys.iter().map(|key| (*key).to_string()).collect()
}

/// The ExternalSecrets of the ESO bench: `count` of them spread over the namespaces,
/// 2 % failing with a missing key, about 1 % late, about 0.5 % never synced, the rest
/// synced within the last hour.
pub(crate) fn bench_external_secrets(
    count: usize,
    namespaces: &[String],
    start: UnixMillis,
    rng: &mut Rng,
) -> Vec<EsModel> {
    let failing = count / 50;
    let late = count / 100;
    let unknown = count / 200;
    let mut sync_kinds = Vec::with_capacity(count);
    sync_kinds.extend(std::iter::repeat_n(0_u8, failing));
    sync_kinds.extend(std::iter::repeat_n(1_u8, late));
    sync_kinds.extend(std::iter::repeat_n(2_u8, unknown));
    sync_kinds.resize(count, 3);
    shuffle(&mut sync_kinds, rng);

    let namespace_count = namespaces.len().max(1);
    let mut models = Vec::with_capacity(count);
    for (index, sync_kind) in sync_kinds.into_iter().enumerate() {
        let namespace = namespaces[index % namespace_count].clone();
        let round = index / namespace_count;
        let base = SECRET_NAMES[round % SECRET_NAMES.len()];
        let name = if round < SECRET_NAMES.len() {
            base.to_string()
        } else {
            format!("{base}-{}", round / SECRET_NAMES.len() + 1)
        };
        let keys = bench_keys(base);
        let created_at = start - i64::try_from(rng.between(2, 200)).unwrap_or(2) * DAY;
        let recent = start - i64::try_from(rng.below(55)).unwrap_or(0) * MINUTE - MINUTE;
        let (sync, keys, secret_keys) = match sync_kind {
            0 => {
                // Asks for a key the provider does not have: the Secret keeps the keys of
                // the last successful sync.
                let since = start - i64::try_from(rng.between(20, 360)).unwrap_or(20) * MINUTE;
                let mut wanted = keys.clone();
                wanted.push("rotation-token".to_string());
                let sync = EsSync::Failing {
                    refreshed_at: since - 5 * MINUTE,
                    since,
                };
                (sync, wanted, Some(keys))
            }
            1 => {
                let refreshed_at = start - 3 * HOUR - recent.rem_euclid(HOUR);
                (EsSync::Late { refreshed_at }, keys.clone(), Some(keys))
            }
            2 => (EsSync::Unknown, keys, None),
            _ => (
                EsSync::Synced {
                    refreshed_at: recent,
                },
                keys.clone(),
                Some(keys),
            ),
        };
        models.push(EsModel {
            namespace,
            name,
            store_kind: "ClusterSecretStore",
            store: BENCH_STORE,
            keys,
            secret_keys,
            sync,
            created_at,
            number: 10_000 + index as u64,
        });
    }
    models
}

/// The S1 ExternalSecret: maps `username` and `password`, failing for an hour because
/// its store is denied; its Secret only has `username`.
pub(crate) fn s1_external_secret(start: UnixMillis) -> EsModel {
    EsModel {
        namespace: S1_NAMESPACE.to_string(),
        name: S1_EXTERNAL_SECRET.to_string(),
        store_kind: "SecretStore",
        store: S1_SECRET_STORE,
        keys: vec!["username".to_string(), "password".to_string()],
        secret_keys: Some(vec!["username".to_string()]),
        sync: EsSync::Failing {
            refreshed_at: start - 2 * HOUR,
            since: start - HOUR,
        },
        created_at: start - 10 * DAY,
        number: 9_000,
    }
}

/// The ExternalSecrets of the two other stories (see [`crate::stories`]): the synced one
/// of the multi-track story, whose Secret lacks the key its Pods read, and the failing
/// one of S4, whose Secret is stale but complete.
pub(crate) fn story_external_secrets(start: UnixMillis) -> Vec<EsModel> {
    let multi_keys: Vec<String> = MULTI_SECRET_KEYS
        .iter()
        .map(|key| key.to_string())
        .collect();
    vec![
        EsModel {
            namespace: S1_NAMESPACE.to_string(),
            name: MULTI_SECRET.to_string(),
            store_kind: "ClusterSecretStore",
            store: BENCH_STORE,
            keys: multi_keys.clone(),
            secret_keys: Some(multi_keys),
            sync: EsSync::Synced {
                refreshed_at: start - 20 * MINUTE,
            },
            created_at: start - 40 * DAY,
            number: 9_001,
        },
        EsModel {
            namespace: S1_NAMESPACE.to_string(),
            name: S4_SECRET.to_string(),
            store_kind: "SecretStore",
            store: S1_SECRET_STORE,
            keys: vec![S4_KEY.to_string()],
            secret_keys: Some(vec![S4_KEY.to_string()]),
            sync: EsSync::Failing {
                refreshed_at: start - 2 * HOUR,
                since: start - HOUR,
            },
            created_at: start - 20 * DAY,
            number: 9_002,
        },
    ]
}

/// The ConfigMap of the multi-track story in `PartialObjectMetadata` form, its key names
/// in `managedFields`: present, so its node is healthy.
pub(crate) fn story_config_map_json(start: UnixMillis) -> Value {
    json!({
        "apiVersion": "meta.k8s.io/v1",
        "kind": "PartialObjectMetadata",
        "metadata": {
            "name": MULTI_CONFIG_MAP,
            "namespace": S1_NAMESPACE,
            "uid": uid(8, 1),
            "creationTimestamp": rfc3339(start - 40 * DAY),
            "managedFields": [{"manager": "kubectl-client-side-apply", "operation": "Update",
                "fieldsType": "FieldsV1",
                "fieldsV1": {"f:data": {".": {}, "f:region": {}, "f:currency": {}}}}],
        },
    })
}

/// Fisher-Yates shuffle with the dataset generator.
fn shuffle<T>(items: &mut [T], rng: &mut Rng) {
    for index in (1..items.len()).rev() {
        let other = rng.index(index + 1);
        items.swap(index, other);
    }
}

/// The JSON of an ExternalSecret.
pub(crate) fn external_secret_json(model: &EsModel) -> Value {
    let data: Vec<Value> = model
        .keys
        .iter()
        .map(|key| {
            json!({"secretKey": key,
                "remoteRef": {"key": format!("{}/{}", model.namespace, model.name), "property": key}})
        })
        .collect();
    let mut object = json!({
        "apiVersion": "external-secrets.io/v1",
        "kind": "ExternalSecret",
        "metadata": {"name": model.name, "namespace": model.namespace,
            "uid": uid(3, model.number), "creationTimestamp": rfc3339(model.created_at)},
        "spec": {
            "refreshInterval": "1h",
            "secretStoreRef": {"kind": model.store_kind, "name": model.store},
            "target": {"name": model.name, "creationPolicy": "Owner"},
            "data": data,
        },
    });
    if let Some(status) = external_secret_status(model) {
        object["status"] = status;
    }
    object
}

/// The `status` of an ExternalSecret, `None` when it never synced.
fn external_secret_status(model: &EsModel) -> Option<Value> {
    let ready = |status: &str, reason: &str, message: &str, since: UnixMillis| {
        json!([{"type": "Ready", "status": status, "reason": reason, "message": message,
            "lastTransitionTime": rfc3339(since)}])
    };
    let status = match model.sync {
        EsSync::Synced { refreshed_at } | EsSync::Late { refreshed_at } => json!({
            "refreshTime": rfc3339(refreshed_at),
            "binding": {"name": model.name},
            "conditions": ready("True", "SecretSynced", "secret synced", model.created_at),
        }),
        EsSync::Failing {
            refreshed_at,
            since,
        } => json!({
            "refreshTime": rfc3339(refreshed_at),
            "binding": {"name": model.name},
            "conditions": ready("False", "SecretSyncedError", SYNC_ERROR_MESSAGE, since),
        }),
        EsSync::Unknown => return None,
    };
    Some(status)
}

/// The SecretStore of S1: provider `kubernetes`, denied access to its source namespace.
pub(crate) fn s1_secret_store_json(start: UnixMillis) -> Value {
    json!({
        "apiVersion": "external-secrets.io/v1",
        "kind": "SecretStore",
        "metadata": {"name": S1_SECRET_STORE, "namespace": S1_NAMESPACE, "uid": uid(4, 1),
            "creationTimestamp": rfc3339(start - 30 * DAY)},
        "spec": {"provider": {"kubernetes": {}}},
        "status": {"conditions": [{"type": "Ready", "status": "False", "reason": "ValidationFailed",
            "message": "AccessDenied: secrets \"db-source\" is forbidden: User \"system:serviceaccount:payments:eso-reader\" cannot get resource \"secrets\" in API group \"\" in the namespace \"vault\"",
            "lastTransitionTime": rfc3339(start - HOUR - MINUTE)}]},
    })
}

/// A value the `fake` provider of the bench store holds: it must never reach the UI
/// (the YAML tab redacts every provider value).
pub(crate) const BENCH_PROVIDER_WITNESS: &str = "kd-witness-bench-provider";

/// The ClusterSecretStore of the bench: provider `fake` (with literal values, as a
/// real `fake` store has), ready.
pub(crate) fn bench_store_json(start: UnixMillis) -> Value {
    json!({
        "apiVersion": "external-secrets.io/v1",
        "kind": "ClusterSecretStore",
        "metadata": {"name": BENCH_STORE, "uid": uid(4, 2),
            "creationTimestamp": rfc3339(start - 60 * DAY)},
        "spec": {"provider": {"fake": {"data": [
            {"key": "bench", "value": BENCH_PROVIDER_WITNESS},
            {"key": "bench-map", "valueMap": {"password": BENCH_PROVIDER_WITNESS}},
        ]}}},
        "status": {"conditions": [{"type": "Ready", "status": "True", "reason": "Valid",
            "message": "store validated", "lastTransitionTime": rfc3339(start - 60 * DAY)}]},
    })
}

/// The target Secret of an ExternalSecret in `PartialObjectMetadata` form (the metadata
/// watch never sees values), its key names in `managedFields`. `None` when the Secret
/// does not exist.
pub(crate) fn secret_json(model: &EsModel) -> Option<Value> {
    let keys = model.secret_keys.as_ref()?;
    let mut data_fields = Map::new();
    data_fields.insert(".".to_string(), json!({}));
    for key in keys {
        data_fields.insert(format!("f:{key}"), json!({}));
    }
    let name = if model.name == S1_EXTERNAL_SECRET {
        S1_SECRET
    } else {
        model.name.as_str()
    };
    Some(json!({
        "apiVersion": "meta.k8s.io/v1",
        "kind": "PartialObjectMetadata",
        "metadata": {
            "name": name,
            "namespace": model.namespace,
            "uid": uid(5, model.number),
            "creationTimestamp": rfc3339(model.created_at + MINUTE),
            "labels": {"reconcile.external-secrets.io/managed": "true"},
            "managedFields": [{"manager": "external-secrets", "operation": "Update",
                "fieldsType": "FieldsV1", "fieldsV1": {"f:data": data_fields}}],
            "ownerReferences": [{"apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
                "name": model.name, "uid": uid(3, model.number), "controller": true}],
        },
    }))
}

/// The `UpdateFailed` Warning Event of a failing ExternalSecret, `None` otherwise.
pub(crate) fn update_failed_event_json(model: &EsModel, start: UnixMillis) -> Option<Value> {
    let EsSync::Failing { since, .. } = model.sync else {
        return None;
    };
    let index = model
        .missing_key()
        .and_then(|key| model.keys.iter().position(|candidate| candidate == key))
        .unwrap_or(0);
    let cause = if model.store_kind == "SecretStore" {
        "AccessDenied"
    } else {
        "key not found in fake provider"
    };
    Some(json!({
        "apiVersion": "v1",
        "kind": "Event",
        "metadata": {"name": format!("{}.{:x}", model.name, 0x187a_3c5d_u64 + model.number),
            "namespace": model.namespace, "uid": uid(6, model.number),
            "creationTimestamp": rfc3339(since)},
        "involvedObject": {"apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
            "namespace": model.namespace, "name": model.name, "uid": uid(3, model.number)},
        "type": "Warning",
        "reason": "UpdateFailed",
        "message": format!("error processing spec.data[{index}] (key: {}/{}), err: {cause}",
            model.namespace, model.name),
        "count": 12,
        "firstTimestamp": rfc3339(since),
        "lastTimestamp": rfc3339(start - MINUTE),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_percent_of_the_bench_fails_with_a_missing_key() {
        let namespaces: Vec<String> = (0..50).map(super::super::names::namespace_name).collect();
        let models = bench_external_secrets(500, &namespaces, 1_794_643_200_000, &mut Rng::new(1));
        assert_eq!(models.len(), 500);
        let failing: Vec<&EsModel> = models
            .iter()
            .filter(|model| matches!(model.sync, EsSync::Failing { .. }))
            .collect();
        assert_eq!(failing.len(), 10);
        assert!(
            failing
                .iter()
                .all(|model| model.missing_key() == Some("rotation-token"))
        );
        let mut names: Vec<(&str, &str)> = models
            .iter()
            .map(|model| (model.namespace.as_str(), model.name.as_str()))
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 500, "names are unique");
    }
}
