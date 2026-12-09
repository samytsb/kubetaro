//! Secrets and ConfigMaps, metadata only.

use serde::{Deserialize, Serialize};

use super::meta::{KeyNames, Meta};

/// A Secret, metadata only.
///
/// This type has no field able to carry a value: only sanitized metadata and key names
/// read from `managedFields`. Its `Debug`, serde and store forms are therefore safe.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecretMeta {
    /// Sanitized metadata.
    pub meta: Meta,
    /// Key names (`f:data`, `f:stringData`, `f:binaryData`).
    pub keys: KeyNames,
}

/// A ConfigMap, metadata only.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConfigMapMeta {
    /// Sanitized metadata.
    pub meta: Meta,
    /// Key names (`f:data`, `f:binaryData`).
    pub keys: KeyNames,
}
