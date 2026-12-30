//! The contract of the live path (v0.1): the types every live module shares.
//!
//! The five live modules depend only on this module, on [`crate::model`] and on `kd-api`, never on
//! each other:
//!
//! ```text
//!   kubeconfig  ── produces ──>  ContextSpec { ClusterTarget, AuthSpec, ... }
//!   auth        ── AuthSpec ──>  impl CredentialSource
//!   transport   ── ClusterTarget + Arc<dyn CredentialSource> ──> impl ApiTransport
//!   watch       ── Arc<dyn ApiTransport> + ResourceSpec ──> stream of WatchEvent
//!   identity    ── Arc<dyn ApiTransport> ──> confirmed identity, rules, partition key
//!   (live host) ── WatchEvent::into_delta ──> Engine::apply_delta
//! ```
//!
//! The live host of kd-shell (`kd_shell::live`) wires them together; tests replace the real transport
//! with `fake::FakeApiServer` (feature `testkit`, or `cfg(test)`).
//!
//! # Conventions every live module follows
//!
//! - **Secrets.** Tokens, client keys, client certificates, exec plugin arguments and
//!   environment values, proxy URLs and the login-shell environment dump are held in
//!   [`secrecy::SecretString`] (or a type of this module that wraps one). They never
//!   reach a log, a `Debug` output, an error message, the store or the UI. Plugin stderr
//!   is shown live in the UI only, sanitized, never logged ([`credentials::AuthProgress`]).
//! - **Errors.** Each module has its own `thiserror` error type that implements
//!   [`HasCode`]: the code is a [`kd_api::Code`], the parameters are names only (never a
//!   value from the list above). `Display` texts are English, for logs; the UI renders
//!   the code with the catalog.
//! - **Async.** Trait methods that do I/O return a [`BoxFuture`], so that the traits stay
//!   usable as `Arc<dyn Trait>` (an `async fn` in a trait is not object safe).
//! - **Time.** Wall-clock times are [`kd_api::UnixMillis`]; delays and timeouts use
//!   `tokio::time`, so tests run with the tokio clock paused.
//! - **No real cluster.** Nothing here reads `~/.kube/config` or the process
//!   environment by itself: paths and environment values are always passed in by the
//!   caller, so tests give fixture files and fake values.

pub mod api;
pub mod auth_spec;
pub mod context;
pub mod credentials;
pub mod env_dump;
pub mod resource;
pub mod target;
pub mod upgrade;
pub mod watch_event;

#[cfg(any(test, feature = "testkit"))]
pub mod fake;

use std::future::Future;
use std::pin::Pin;

use kd_api::{Code, Params};

pub use self::api::{
    ApiRequest, ApiResponse, ApiTransport, BodyStream, TransportError, asked_again,
    code_for_status, date_header, retry_after,
};
pub use self::auth_spec::{
    AuthMethod, AuthSpec, BearerSource, ClientCertificateSource, ExecEnvVar, ExecInteractiveMode,
    ExecSpec, PemSource, UnsupportedAuth,
};
pub use self::context::ContextSpec;
pub use self::credentials::{
    AuthError, AuthProgress, ClientIdentity, CredentialSource, Credentials, EXPIRY_MARGIN_MS,
    RefreshReason, StaticCredentialSource,
};
pub use self::env_dump::{
    ENV_DUMP_FLAG, EnvDumpError, IDENTITY_ENV_VARS, RESOLVING_ENV_VAR, ResolvedEnv, parse_env_dump,
    write_env_dump,
};
pub use self::resource::{ResourcePathError, ResourceSpec};
pub use self::target::{
    CaBundle, CaBundleError, ClusterTarget, ProxyEnv, ProxyUrl, TlsVerification, TrustAnchors,
};
pub use self::upgrade::{AsyncIo, UpgradedIo, is_upgrade};
pub use self::watch_event::{RawObject, WatchEvent, WatchFailure};

/// A boxed future that can move between threads, returned by the async methods of the
/// live traits (see the module documentation, "Async").
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// An error (or a state) that the UI shows through the catalog: a code and its
/// parameters.
///
/// Every error type of the live modules implements it. Parameters use the names of
/// [`kd_api::codes::param`] and carry names only (a plugin name, a path, a context),
/// never a token, an argument, an environment value or plugin output.
pub trait HasCode {
    /// The code the UI renders.
    fn code(&self) -> Code;

    /// The parameters of the code; empty by default.
    fn params(&self) -> Params {
        Params::new()
    }
}

/// Builds [`Params`] from `(name, value)` pairs; a small helper for [`HasCode`]
/// implementations.
pub fn params_of<const N: usize>(pairs: [(&str, Option<String>); N]) -> Params {
    pairs
        .into_iter()
        .filter_map(|(name, value)| value.map(|value| (name.to_string(), value)))
        .collect()
}
