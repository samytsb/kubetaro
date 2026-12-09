//! Decode errors and undecoded objects.

use kd_api::{Code, Kind, Scope};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::interner::{Interner, Sym};
use super::wire::peek_identity;

/// A decode failure: a `decode.*` code and the JSON path of the failing field.
///
/// The serde error text is never kept: it may quote a value.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
#[error("{code} at {json_path}")]
pub struct DecodeError {
    /// The `decode.*` code.
    pub code: Code,
    /// JSON path of the failing field (`spec.containers[0].env[1].valueFrom`), or `.`.
    pub json_path: String,
}

impl DecodeError {
    /// Builds an error from a code and a path.
    pub fn new(code: Code, json_path: &str) -> Self {
        DecodeError {
            code,
            json_path: json_path.to_string(),
        }
    }

    /// Converts a `serde_path_to_error` failure, keeping only a code and the path.
    pub fn from_serde(error: serde_path_to_error::Error<serde_json::Error>) -> Self {
        let json_path = error.path().to_string();
        let inner = error.inner();
        let code = match inner.classify() {
            serde_json::error::Category::Syntax | serde_json::error::Category::Eof => {
                Code::DecodeInvalidJson
            }
            serde_json::error::Category::Io => Code::DecodeInvalidJson,
            serde_json::error::Category::Data => {
                // Only the first words are inspected, never logged.
                if inner.to_string().starts_with("missing field") {
                    Code::DecodeMissingField
                } else {
                    Code::DecodeInvalidValue
                }
            }
        };
        DecodeError { code, json_path }
    }
}

/// An object that could not be decoded. It stays visible as a raw node
/// ("undecoded (vX)") and is counted per (kind, namespace) in the status bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Undecoded {
    /// Kind the decoder expected.
    pub kind: Kind,
    /// `metadata.namespace`, if it could be read.
    #[serde(default)]
    pub namespace: Option<Sym>,
    /// `metadata.name`, if it could be read.
    #[serde(default)]
    pub name: Option<Sym>,
    /// `apiVersion`, if it could be read.
    #[serde(default)]
    pub api_version: Option<Sym>,
    /// The `decode.*` code of the failure.
    pub code: Code,
    /// JSON path of the failing field.
    #[serde(default)]
    pub json_path: String,
}

impl Undecoded {
    /// Records the failure to decode `json` as `kind`, reading what identity it can.
    pub fn from_failure(
        kind: Kind,
        json: &str,
        error: &DecodeError,
        interner: &mut Interner,
    ) -> Self {
        let identity = peek_identity(json).unwrap_or_default();
        Undecoded {
            kind,
            namespace: interner.intern_opt(identity.metadata.namespace.as_deref()),
            name: interner.intern_opt(identity.metadata.name.as_deref()),
            api_version: interner.intern_opt(identity.api_version.as_deref()),
            code: error.code,
            json_path: error.json_path.clone(),
        }
    }

    /// The scope this record is counted in.
    pub fn scope(&self) -> Scope {
        Scope {
            kind: self.kind,
            namespace: self
                .namespace
                .as_ref()
                .map(|namespace| namespace.to_string()),
        }
    }
}

/// The result of decoding a list: decoded items, undecoded items and the list
/// `resourceVersion`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DecodedList<T> {
    /// Items that decoded.
    pub items: Vec<T>,
    /// Items that did not decode.
    pub undecoded: Vec<Undecoded>,
    /// `metadata.resourceVersion` of the list (a resume token, never an order).
    pub resource_version: Option<String>,
}
