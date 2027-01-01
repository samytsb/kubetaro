//! The real [`ApiTransport`]: hyper 1 + hyper-util pooled client + rustls.
//!
//! # Rules
//!
//! - **URL**: the path and query of each [`crate::live::ApiRequest`] are appended to
//!   [`ClusterTarget::server`] (path prefixes such as Rancher's are kept). A request
//!   whose URI has a scheme or a host is refused ([`TransportError::InvalidRequest`]).
//! - **TLS**: rustls with the ring provider, built with
//!   `ClientConfig::builder_with_provider` (never the process default provider).
//!   [`crate::live::TrustAnchors::Bundle`] trusts only its certificates;
//!   [`crate::live::TrustAnchors::System`] loads rustls-native-certs once per process;
//!   [`crate::live::TlsVerification::InsecureSkipVerify`] uses a verifier that accepts
//!   any certificate (still checks handshake signatures). `tls_server_name` replaces
//!   the host for SNI and verification. ALPN offers `h2` and `http/1.1` (HTTP/2 when the
//!   server negotiates it).
//! - **Proxy**: [`ClusterTarget::proxy_url`] wins; otherwise
//!   [`TransportOptions::proxy_env`] (`HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY` of the
//!   resolved environment, never of the app process), read like client-go: a
//!   `localhost` or loopback server is never proxied, and a `NO_PROXY` entry
//!   `host:port` matches that port only. `http://` proxies are used through
//!   a CONNECT tunnel, `socks5://` and `socks5h://` through SOCKS5 (host names resolved
//!   by the proxy, like kubectl). A proxy failure is [`TransportError::Proxy`] without
//!   the proxy URL.
//! - **Auth layer**: a tower `Layer` adds `Authorization: Bearer` from
//!   [`CredentialSource::current`] (the header value is marked sensitive with
//!   `HeaderValue::set_sensitive(true)`); on a 401 it calls
//!   `refresh(RefreshReason::Unauthorized)` once and resends, unless the credentials
//!   already changed since the request left (another request refreshed them): then it
//!   resends with those. A second 401 is returned.
//!   When [`crate::live::Credentials::serial`] changes and a client identity is
//!   present, the TLS connector is rebuilt (new connections only; existing watches end
//!   and resume).
//! - **Timeouts**: connect [`TransportOptions::connect_timeout`] (TCP, proxy handshake
//!   and TLS together); response headers [`TransportOptions::header_timeout`]; the body
//!   has no timeout (watches have their own client deadline in the `watch` module).
//!   HTTP/2 connections send a keep-alive ping so that a half-open connection is noticed.
//! - **Upgrades**: a request with an `Upgrade` header ([`crate::live::is_upgrade`], the
//!   shell in a container) gets a connection of its own that offers HTTP/1.1 only, through
//!   the same proxy, TLS and credentials; its `101` response carries the connection
//!   ([`crate::live::UpgradedIo`]). It never goes back to the pool.
//! - **Statuses**: every HTTP status is a response (a 429 keeps its `Retry-After`
//!   header for the caller, see [`crate::live::retry_after`]); only the 401 is handled
//!   here.
//! - **Logs**: never a header value or a body; errors keep the server host and a short
//!   reason.
//!
//! The request scheduler (at most six LIST requests at once, visible view first) lives
//! in the `watch` module, next to the lists it orders. This module also offers
//! [`raise_open_files_limit`], called once at startup.
//!
//! # Tests
//!
//! Unit tests use the auth layer over `crate::live::fake::FakeApiServer`. Integration
//! tests (`crates/core/tests/engine/transport_*.rs`) run TLS servers on `127.0.0.1` only, with
//! test certificates from `crates/core/tests/fixtures/transport/`.

mod auth;
mod client;
mod errors;
mod nofile;
mod proxy;
mod tls;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tower::{ServiceBuilder, ServiceExt};

use crate::live::{
    ApiRequest, ApiResponse, ApiTransport, BoxFuture, ClusterTarget, CredentialSource, ProxyEnv,
    TransportError,
};

pub use self::nofile::{OPEN_FILES_CEILING, OpenFilesLimit, raise_open_files_limit};

/// How the transport connects.
#[derive(Debug, Clone)]
pub struct TransportOptions {
    /// Proxy variables of the resolved environment.
    pub proxy_env: ProxyEnv,
    /// TCP + TLS connect timeout (10 s by default).
    pub connect_timeout: Duration,
    /// Time to wait for response headers (30 s by default).
    pub header_timeout: Duration,
    /// `User-Agent` sent with every request (unless the request sets its own).
    pub user_agent: String,
}

impl Default for TransportOptions {
    fn default() -> Self {
        TransportOptions {
            proxy_env: ProxyEnv::none(),
            connect_timeout: Duration::from_secs(10),
            header_timeout: Duration::from_secs(30),
            user_agent: format!("kubetaro/{}", env!("CARGO_PKG_VERSION")),
        }
    }
}

/// The hyper + rustls transport of one context.
///
/// Cheap to share behind an `Arc<dyn ApiTransport>`; requests can run concurrently
/// (connection pool, HTTP/2 multiplexing when negotiated).
pub struct HyperTransport {
    target: ClusterTarget,
    service: auth::AuthService<client::HyperService>,
}

impl HyperTransport {
    /// Builds the transport. Fails on an unusable server URL, CA bundle,
    /// `tls-server-name`, proxy URL or user agent (no connection is opened here).
    pub fn new(
        target: ClusterTarget,
        credentials: Arc<dyn CredentialSource>,
        options: TransportOptions,
    ) -> Result<Self, TransportError> {
        let shared = Arc::new(client::Shared::new(&target, &options)?);
        let service = ServiceBuilder::new()
            .layer(auth::AuthLayer::new(credentials))
            .service(client::HyperService::new(shared));
        Ok(HyperTransport { target, service })
    }

    /// The target this transport connects to.
    pub fn target(&self) -> &ClusterTarget {
        &self.target
    }
}

impl ApiTransport for HyperTransport {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        Box::pin(self.service.clone().oneshot(request))
    }
}

/// The auth layer of [`HyperTransport`] over any other [`ApiTransport`]: adds the
/// bearer token of a [`CredentialSource`] to each request and handles a 401 with one
/// refresh, exactly as the real transport does.
///
/// Meant for tests and tools that talk to an in-process server (such as the
/// `FakeApiServer` of the testkit), so that the credential path (exec plugin, token
/// file) is exercised end to end without a socket. A client certificate cannot be
/// used over it: the inner transport has no TLS.
pub struct AuthorizedTransport {
    service: auth::AuthService<InnerTransport>,
}

impl AuthorizedTransport {
    /// Wraps `inner` with the credentials of `credentials`.
    pub fn new(inner: Arc<dyn ApiTransport>, credentials: Arc<dyn CredentialSource>) -> Self {
        let service = ServiceBuilder::new()
            .layer(auth::AuthLayer::new(credentials))
            .service(InnerTransport(inner));
        AuthorizedTransport { service }
    }
}

impl ApiTransport for AuthorizedTransport {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        Box::pin(self.service.clone().oneshot(request))
    }
}

impl fmt::Debug for AuthorizedTransport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthorizedTransport")
            .finish_non_exhaustive()
    }
}

/// An [`ApiTransport`] as the inner tower service of the auth layer.
#[derive(Clone)]
struct InnerTransport(Arc<dyn ApiTransport>);

impl tower::Service<ApiRequest> for InnerTransport {
    type Response = ApiResponse;
    type Error = TransportError;
    type Future = BoxFuture<'static, Result<ApiResponse, TransportError>>;

    fn poll_ready(
        &mut self,
        _context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: ApiRequest) -> Self::Future {
        let inner = Arc::clone(&self.0);
        Box::pin(async move { inner.send(request).await })
    }
}

impl fmt::Debug for HyperTransport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HyperTransport")
            .field("server", &self.target.server)
            .field("insecure", &self.target.is_insecure())
            .finish_non_exhaustive()
    }
}
