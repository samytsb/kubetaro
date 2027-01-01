//! Private wire structs: a Pod as the API server sends it, reduced to the kept fields.
//!
//! Each struct declares only the fields that the compact [`crate::model::Pod`] keeps.
//! serde skips every other field (env literal `value`s, probes, commands,
//! termination messages, the rest of the spec) with [`serde::de::IgnoredAny`], so their
//! content is never allocated. Metadata goes through the shared sanitizer
//! [`crate::model::wire::WireMeta`].
//!
//! Decoding is tolerant:
//! - every struct uses `#[serde(default)]`: a field the API server leaves out takes its
//!   default value instead of failing the whole Pod;
//! - every field that is not an `Option` uses [`null_as_default`]: a field sent as JSON
//!   `null` (third-party controllers, `kubectl create --dry-run -o yaml`, hand-written
//!   fixtures) is read like a missing field. `Option` fields already read `null` as
//!   `None`.

use std::fmt;

use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::model::wire::WireMeta;

/// Longest text read as a quantity.
const MAX_QUANTITY_BYTES: usize = 64;

/// Reads a field whose JSON value may be `null`: `null` gives the default value, as if
/// the field were missing.
///
/// `#[serde(default)]` alone covers a missing field only; without this function a `null`
/// list, string, number, boolean or object would reject the whole Pod.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    let value = Option::<T>::deserialize(deserializer)?;
    Ok(value.unwrap_or_default())
}

/// Reads a quantity: a text, or the number of a hand-written object. Anything else is no
/// quantity and never rejects the Pod.
fn quantity_text<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    struct Quantity;

    impl<'de> Visitor<'de> for Quantity {
        type Value = Option<String>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a quantity")
        }

        fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
            // The longest quantity of the API server is far shorter.
            Ok((text.len() <= MAX_QUANTITY_BYTES).then(|| text.to_string()))
        }

        fn visit_u64<E: de::Error>(self, number: u64) -> Result<Self::Value, E> {
            Ok(Some(number.to_string()))
        }

        fn visit_f64<E: de::Error>(self, number: f64) -> Result<Self::Value, E> {
            Ok(Some(number.to_string()))
        }

        fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Self::Value, A::Error> {
            while items.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
            while fields.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }

    deserializer.deserialize_any(Quantity)
}

/// A Pod: a `PodList` item or the object of a watch event.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WirePod {
    /// `kind`: present in watch events, absent in list items.
    pub kind: Option<String>,
    /// `metadata`, sanitized.
    #[serde(deserialize_with = "null_as_default")]
    pub metadata: WireMeta,
    /// `spec`.
    #[serde(deserialize_with = "null_as_default")]
    pub spec: WirePodSpec,
    /// `status`.
    #[serde(deserialize_with = "null_as_default")]
    pub status: WirePodStatus,
}

/// The kept part of `spec`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WirePodSpec {
    /// `nodeName`.
    pub node_name: Option<String>,
    /// `containers`.
    #[serde(deserialize_with = "null_as_default")]
    pub containers: Vec<WireContainer>,
    /// `initContainers`.
    #[serde(deserialize_with = "null_as_default")]
    pub init_containers: Vec<WireContainer>,
    /// `ephemeralContainers` (same fields as regular containers for what is kept).
    #[serde(deserialize_with = "null_as_default")]
    pub ephemeral_containers: Vec<WireContainer>,
    /// `volumes`.
    #[serde(deserialize_with = "null_as_default")]
    pub volumes: Vec<WireVolume>,
    /// `imagePullSecrets`.
    #[serde(deserialize_with = "null_as_default")]
    pub image_pull_secrets: Vec<WireNameRef>,
    /// `serviceAccountName`.
    pub service_account_name: Option<String>,
    /// `overhead` (of the RuntimeClass).
    #[serde(deserialize_with = "null_as_default")]
    pub overhead: WireQuantities,
}

/// The kept part of a container: its name, its `restartPolicy`, its references, its
/// image, its ports, its requests and its limits.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireContainer {
    /// `name`.
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
    /// `restartPolicy` (only meaningful for init containers: `Always` means sidecar).
    pub restart_policy: Option<String>,
    /// `env`.
    #[serde(deserialize_with = "null_as_default")]
    pub env: Vec<WireEnvVar>,
    /// `envFrom`.
    #[serde(deserialize_with = "null_as_default")]
    pub env_from: Vec<WireEnvFromSource>,
    /// `image`.
    pub image: Option<String>,
    /// `ports`.
    #[serde(deserialize_with = "null_as_default")]
    pub ports: Vec<WireContainerPort>,
    /// `resources`.
    #[serde(deserialize_with = "null_as_default")]
    pub resources: WireResources,
}

/// `resources` of a container. `claims` is skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireResources {
    /// `requests`.
    #[serde(deserialize_with = "null_as_default")]
    pub requests: WireQuantities,
    /// `limits`.
    #[serde(deserialize_with = "null_as_default")]
    pub limits: WireQuantities,
}

/// The two quantities the app adds up. The others (`ephemeral-storage`, GPUs) are
/// skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireQuantities {
    /// `cpu`.
    #[serde(deserialize_with = "quantity_text")]
    pub cpu: Option<String>,
    /// `memory`.
    #[serde(deserialize_with = "quantity_text")]
    pub memory: Option<String>,
}

/// One `ports` entry of a container. `hostPort` and `hostIP` are skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireContainerPort {
    /// `name`.
    pub name: Option<String>,
    /// `containerPort` (an int32 for the API server; read wide, checked at conversion).
    pub container_port: Option<i64>,
    /// `protocol`.
    pub protocol: Option<String>,
}

/// One `env` entry.
///
/// Neither `name` nor `value` is declared: an env literal value is never allocated.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireEnvVar {
    /// `valueFrom`.
    pub value_from: Option<WireEnvVarSource>,
}

/// `env[].valueFrom`. `fieldRef` and `resourceFieldRef` are skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireEnvVarSource {
    /// `secretKeyRef`.
    pub secret_key_ref: Option<WireKeySelector>,
    /// `configMapKeyRef`.
    pub config_map_key_ref: Option<WireKeySelector>,
}

/// `secretKeyRef` or `configMapKeyRef`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireKeySelector {
    /// `name` of the Secret or ConfigMap.
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
    /// `key` read.
    #[serde(deserialize_with = "null_as_default")]
    pub key: String,
    /// `optional`.
    pub optional: Option<bool>,
}

/// One `envFrom` entry. `prefix` is skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireEnvFromSource {
    /// `secretRef`.
    pub secret_ref: Option<WireOptionalRef>,
    /// `configMapRef`.
    pub config_map_ref: Option<WireOptionalRef>,
}

/// `envFrom[].secretRef` or `envFrom[].configMapRef`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireOptionalRef {
    /// `name`.
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
    /// `optional`.
    pub optional: Option<bool>,
}

/// `imagePullSecrets[]`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireNameRef {
    /// `name`.
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
}

/// One `volumes` entry. Only `secret`, `configMap`, `projected` and the claim name of
/// `persistentVolumeClaim` are read; every other volume type (`emptyDir`, `hostPath`...)
/// is skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireVolume {
    /// `name` of the volume in the Pod spec.
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
    /// `secret`.
    pub secret: Option<WireSecretVolume>,
    /// `configMap`.
    pub config_map: Option<WireNamedSource>,
    /// `projected`.
    pub projected: Option<WireProjectedVolume>,
    /// `persistentVolumeClaim`.
    pub persistent_volume_claim: Option<WireClaimSource>,
}

/// `volumes[].persistentVolumeClaim`: only `claimName` is read.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireClaimSource {
    /// `claimName`.
    #[serde(deserialize_with = "null_as_default")]
    pub claim_name: String,
}

/// `volumes[].secret`: the Secret is named by `secretName`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireSecretVolume {
    /// `secretName`.
    #[serde(deserialize_with = "null_as_default")]
    pub secret_name: String,
    /// `items`.
    #[serde(deserialize_with = "null_as_default")]
    pub items: Vec<WireKeyToPath>,
    /// `optional`.
    pub optional: Option<bool>,
}

/// `volumes[].configMap`, or a `secret` or `configMap` source of a projected volume:
/// the object is named by `name`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireNamedSource {
    /// `name`.
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
    /// `items`.
    #[serde(deserialize_with = "null_as_default")]
    pub items: Vec<WireKeyToPath>,
    /// `optional`.
    pub optional: Option<bool>,
}

/// `items[]` of a volume: only `key` is kept (`path` and `mode` are skipped).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireKeyToPath {
    /// `key`.
    #[serde(deserialize_with = "null_as_default")]
    pub key: String,
}

/// `volumes[].projected`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireProjectedVolume {
    /// `sources`.
    #[serde(deserialize_with = "null_as_default")]
    pub sources: Vec<WireProjection>,
}

/// One `projected.sources[]` entry. `serviceAccountToken`, `downwardAPI` and
/// `clusterTrustBundle` are skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireProjection {
    /// `secret`.
    pub secret: Option<WireNamedSource>,
    /// `configMap`.
    pub config_map: Option<WireNamedSource>,
}

/// The kept part of `status`. IPs and `qosClass` are skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WirePodStatus {
    /// `phase`.
    pub phase: Option<String>,
    /// `reason`.
    pub reason: Option<String>,
    /// `message` (sanitized at conversion).
    pub message: Option<String>,
    /// `conditions`.
    #[serde(deserialize_with = "null_as_default")]
    pub conditions: Vec<WireCondition>,
    /// `containerStatuses`.
    #[serde(deserialize_with = "null_as_default")]
    pub container_statuses: Vec<WireContainerStatus>,
    /// `initContainerStatuses`.
    #[serde(deserialize_with = "null_as_default")]
    pub init_container_statuses: Vec<WireContainerStatus>,
    /// `ephemeralContainerStatuses`.
    #[serde(deserialize_with = "null_as_default")]
    pub ephemeral_container_statuses: Vec<WireContainerStatus>,
}

/// One `status.conditions[]` entry. `lastProbeTime` is skipped.
///
/// `message` is read for every condition, because JSON gives no field order, and dropped
/// at conversion when the status is a good `True`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireCondition {
    /// `type`.
    #[serde(rename = "type", deserialize_with = "null_as_default")]
    pub condition_type: String,
    /// `status`.
    #[serde(deserialize_with = "null_as_default")]
    pub status: String,
    /// `reason`.
    pub reason: Option<String>,
    /// `message`.
    pub message: Option<String>,
    /// `lastTransitionTime`.
    pub last_transition_time: Option<String>,
}

/// One `containerStatuses[]`, `initContainerStatuses[]` or `ephemeralContainerStatuses[]`
/// entry. Image names, IDs and volume mounts are skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireContainerStatus {
    /// `name`.
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
    /// `ready`.
    #[serde(deserialize_with = "null_as_default")]
    pub ready: bool,
    /// `started`.
    pub started: Option<bool>,
    /// `restartCount`.
    #[serde(deserialize_with = "null_as_default")]
    pub restart_count: u32,
    /// `state`.
    #[serde(deserialize_with = "null_as_default")]
    pub state: WireContainerState,
    /// `lastState`.
    #[serde(deserialize_with = "null_as_default")]
    pub last_state: WireLastState,
    /// `resources`: what its Node applied (Kubernetes 1.33 and later).
    pub resources: Option<WireResources>,
}

/// `state` of a container status.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireContainerState {
    /// `waiting`.
    pub waiting: Option<WireWaiting>,
    /// `running`: only its presence matters (`startedAt` is skipped).
    pub running: Option<IgnoredAny>,
    /// `terminated`.
    pub terminated: Option<WireTerminated>,
}

/// `state.waiting`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireWaiting {
    /// `reason`.
    pub reason: Option<String>,
    /// `message` (the kubelet message, sanitized at conversion).
    pub message: Option<String>,
}

/// `state.terminated`. `message` is never declared: it may hold anything the container
/// wrote to its termination log.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireTerminated {
    /// `reason`.
    pub reason: Option<String>,
    /// `exitCode`.
    #[serde(deserialize_with = "null_as_default")]
    pub exit_code: i32,
    /// `signal`.
    #[serde(deserialize_with = "null_as_default")]
    pub signal: i32,
}

/// `lastState` of a container status: only `terminated` is read.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WireLastState {
    /// `lastState.terminated`.
    pub terminated: Option<WireLastTerminated>,
}

/// `lastState.terminated`. `message` is never declared.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WireLastTerminated {
    /// `reason`.
    pub reason: Option<String>,
    /// `exitCode`.
    #[serde(deserialize_with = "null_as_default")]
    pub exit_code: i32,
    /// `finishedAt`.
    pub finished_at: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::wire::from_json;

    #[test]
    fn null_reads_like_a_missing_field() {
        let status: WireContainerStatus = from_json(
            r#"{"name":null,"ready":null,"restartCount":null,"state":null,"lastState":null}"#,
        )
        .unwrap();
        assert_eq!(status.name, "");
        assert!(!status.ready);
        assert_eq!(status.restart_count, 0);
        assert!(status.state.waiting.is_none());
        assert!(status.last_state.terminated.is_none());
    }

    #[test]
    fn a_wrong_type_is_still_an_error_with_its_path() {
        let error = from_json::<WirePod>(r#"{"spec":{"containers":[{"name":3}]}}"#).unwrap_err();
        assert_eq!(error.json_path, "spec.containers[0].name");
    }
}
