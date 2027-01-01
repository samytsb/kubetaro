//! Identity, permissions and the partition key.
//!
//! # Submodules
//!
//! - [`partition`]: the [`InstallKey`], the [`EnvFingerprint`] and the
//!   [`PartitionKey`], computed locally (usable at startup and offline).
//! - [`review`]: SelfSubjectReview (who the server says we are) and `/version`.
//! - [`rules`]: SelfSubjectRulesReview (what the rules say we may do: a hint).
//! - [`rbac`]: what the app does with refusals: type access from hint and real
//!   requests, the per-namespace fallback plan and its cap, refusal messages.
//!
//! # Rules
//!
//! - **Partition key**: HMAC-SHA-256 with the [`InstallKey`] over
//!   non-secret identity fields only: server URL; SHA-256 of the CA certificates (DER)
//!   or the `system-trust` marker; the `insecure` marker; the kubeconfig user name;
//!   for exec, command, arguments, env names and values; for a client certificate
//!   file or data, its subject and issuer (x509-cert), never the key; whether a token
//!   is present (never the token). Plus the [`EnvFingerprint`]. A renewed token or
//!   certificate keeps the same partition. Hex, lower case: usable as a file name.
//! - **Startup key**: the [`EnvFingerprint`] saved by the previous session for the
//!   context; once the login shell was read, a new fingerprint that differs goes
//!   through the "identité différente" path ([`partition_after_env`]).
//! - **SelfSubjectReview** (`POST /apis/authentication.k8s.io/v1/selfsubjectreviews`):
//!   the identity is normalized per provider (EKS: `extra.canonicalArn` when present);
//!   only the normalized name and the sorted groups are compared, never raw `extra`
//!   (other `extra` values are skipped while parsing, never allocated). 404
//!   (Kubernetes before 1.28) gives [`IdentityCheck::Unavailable`]: identity stays
//!   "non confirmée".
//! - **SelfSubjectRulesReview** (`POST /apis/authorization.k8s.io/v1/
//!   selfsubjectrulesreviews`): a hint only; a real 403 wins. With `incomplete: true`, a
//!   denied answer is [`Allowance::Unknown`] (confirm with a real list).
//! - Minimal hand-written request and response types (serde), no k8s-openapi type.
//!   Requests are built with `kube_core::Request`.
//!
//! # Tests
//!
//! Unit tests in each submodule, and `crates/core/tests/engine/identity_*.rs` over `crate::live::fake::FakeApiServer` with the review fixtures of
//! `tests/fixtures/identity/` (EKS, GKE, AKS) and fixed [`InstallKey::from_bytes`] keys.

pub mod partition;
pub mod rbac;
pub mod review;
pub mod rules;

mod http_json;
use std::path::PathBuf;

use kd_api::Code;
use kd_api::Params;
use kd_api::codes::param;
use thiserror::Error;

use crate::live::{HasCode, TransportError, params_of};

pub use self::http_json::REQUEST_TIMEOUT;
pub use self::partition::{
    EnvFingerprint, EnvRecheck, HmacSha256, InstallKey, PSEUDONYM_LEN, PartitionKey,
    ResolvedPartition, context_tag, env_fingerprint, partition_after_env, partition_key,
    report_pseudonym, startup_partition_key,
};
pub use self::rbac::{
    CanICheck, DEFAULT_NAMESPACE_CAP, NamespaceCapReached, NamespacePlan, NamespaceTracking,
    ObservedAccess, Refusal, TypeAccess, list_watch_hint, plan_namespaces, targeted_get_hint,
};
pub use self::review::{
    ConfirmedIdentity, IdentityCheck, ServerVersion, rbac_user, self_subject_review, server_version,
};
pub use self::rules::{
    Allowance, ResourceRule, RulesIncomplete, RulesReview, self_subject_rules_review,
};

/// Why an identity call failed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IdentityError {
    /// Below HTTP.
    #[error(transparent)]
    Transport(#[from] TransportError),
    /// A non-success status (code from [`crate::live::code_for_status`]).
    #[error("identity request failed with HTTP {http_status}")]
    Status {
        /// The code of the status.
        code: Code,
        /// The status.
        http_status: u16,
    },
    /// The request (headers and body) did not finish within
    /// [`REQUEST_TIMEOUT`] (`watch.unreachable`).
    #[error("identity request did not finish within {seconds} s")]
    Timeout {
        /// The deadline, in seconds.
        seconds: u64,
    },
    /// The body is not the expected review (`decode.invalid_json`).
    #[error("identity response cannot be decoded")]
    InvalidResponse,
    /// The installation key file cannot be read or written (`store.io`).
    #[error("installation key {path} cannot be read or written")]
    KeyFile {
        /// The key file.
        path: PathBuf,
    },
    /// The CA bundle or the client certificate cannot be parsed for the partition key
    /// (`auth.credentials_unreadable`).
    #[error("certificate cannot be parsed for the partition key")]
    Certificate,
}

impl HasCode for IdentityError {
    fn code(&self) -> Code {
        match self {
            IdentityError::Transport(error) => error.code(),
            IdentityError::Status { code, .. } => *code,
            IdentityError::Timeout { .. } => Code::WatchUnreachable,
            IdentityError::InvalidResponse => Code::DecodeInvalidJson,
            IdentityError::KeyFile { .. } => Code::StoreIo,
            IdentityError::Certificate => Code::AuthCredentialsUnreadable,
        }
    }

    fn params(&self) -> Params {
        match self {
            IdentityError::Transport(error) => error.params(),
            IdentityError::KeyFile { path } => {
                params_of([(param::PATH, Some(path.display().to_string()))])
            }
            IdentityError::Status {
                code: Code::ReadFailed,
                http_status,
            } => params_of([(param::STATUS, Some(http_status.to_string()))]),
            _ => Params::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_carry_their_codes() {
        let status = IdentityError::Status {
            code: Code::RbacForbidden,
            http_status: 403,
        };
        assert_eq!(status.code(), Code::RbacForbidden);
        assert_eq!(
            IdentityError::InvalidResponse.code(),
            Code::DecodeInvalidJson
        );
        let key_file = IdentityError::KeyFile {
            path: PathBuf::from("/data/install.key"),
        };
        assert_eq!(key_file.code(), Code::StoreIo);
        assert_eq!(
            key_file.params().get(param::PATH).map(String::as_str),
            Some("/data/install.key")
        );
        let timeout = IdentityError::Timeout { seconds: 30 };
        assert_eq!(timeout.code(), Code::WatchUnreachable);
        assert!(timeout.params().is_empty());
        let transport = IdentityError::from(TransportError::Timeout {
            server: "https://k8s.test:6443".to_string(),
        });
        assert_eq!(transport.code(), Code::WatchUnreachable);
        assert_eq!(
            transport.params().get(param::SERVER).map(String::as_str),
            Some("https://k8s.test:6443")
        );
    }
}
