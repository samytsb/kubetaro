//! The hyper service under the auth layer: builds the pooled hyper-util client of a
//! context (TCP, proxy, TLS), sends requests and reads the `Date` header.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream;
use http::uri::{PathAndQuery, Uri};
use http::{HeaderValue, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_rustls::{
    FixedServerNameResolver, HttpsConnector, HttpsConnectorBuilder, MaybeHttpsStream,
};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::connect::proxy::{SocksV5, Tunnel};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use tokio::net::TcpStream;
use tower::Service;

use super::TransportOptions;
use super::auth::ClientIdentityInUse;
use super::errors::{ConnectTimedOut, ProxyFailure, classify};
use super::proxy::{ProxyRoute, expose_socks_credentials, proxy_route};
use super::tls::TlsSettings;
use crate::live::{
    ApiRequest, ApiResponse, BodyStream, BoxFuture, ClientIdentity, ClusterTarget, TransportError,
    UpgradedIo, is_upgrade,
};

/// Errors inside the connector stack.
type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The pooled HTTP client of one TLS configuration.
type HttpClient = Client<Connector, Full<Bytes>>;

/// HTTP/2 keep-alive ping interval: a half-open connection (a watch that would wait
/// forever) is noticed within interval + timeout.
const HTTP2_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(30);

/// How long a keep-alive ping may wait for its answer.
const HTTP2_KEEP_ALIVE_TIMEOUT: Duration = Duration::from_secs(10);

/// What every request of one transport shares.
pub(crate) struct Shared {
    /// `scheme://host:port`, for errors and logs.
    server_display: String,
    /// The server URL (with its path prefix, without a trailing `/`).
    server: String,
    connect: ConnectSettings,
    header_timeout: Duration,
    user_agent: HeaderValue,
    clients: Mutex<Clients>,
}

/// The clients of a transport: one without client certificate, and one for the
/// current client certificate (rebuilt when its credentials serial changes).
struct Clients {
    plain: HttpClient,
    with_identity: Option<(u64, HttpClient)>,
}

impl Shared {
    /// Checks the target and builds the client without client certificate.
    pub(crate) fn new(
        target: &ClusterTarget,
        options: &TransportOptions,
    ) -> Result<Self, TransportError> {
        let server_uri = target
            .server
            .parse::<Uri>()
            .ok()
            .filter(|uri| {
                matches!(uri.scheme_str(), Some("https" | "http")) && uri.host().is_some()
            })
            .ok_or_else(|| TransportError::InvalidRequest {
                reason: String::from("the server URL is not a valid http(s) URL"),
            })?;
        let user_agent = HeaderValue::from_str(&options.user_agent).map_err(|_| {
            TransportError::InvalidRequest {
                reason: String::from("the user agent is not a valid header value"),
            }
        })?;
        let connect = ConnectSettings {
            tls: TlsSettings::new(target)?,
            proxy: proxy_route(target, &options.proxy_env, &server_uri)?,
            connect_timeout: options.connect_timeout,
        };
        let plain = connect.build_client(None, Versions::All)?;
        Ok(Shared {
            server_display: target.server_for_display(),
            server: target.server.clone(),
            connect,
            header_timeout: options.header_timeout,
            user_agent,
            clients: Mutex::new(Clients {
                plain,
                with_identity: None,
            }),
        })
    }

    /// Sends one request (the auth layer already added the credentials).
    async fn send(&self, mut request: ApiRequest) -> Result<ApiResponse, TransportError> {
        let identity = request.extensions_mut().remove::<ClientIdentityInUse>();
        let upgrade = is_upgrade(&request);
        let client = if upgrade {
            // A connection of its own, in HTTP/1.1: HTTP/2 has no `Upgrade`, and the
            // connection never goes back to a pool.
            self.connect.build_client(
                identity.as_ref().map(|used| &used.identity),
                Versions::Http1,
            )?
        } else {
            self.client_for(identity)?
        };
        let request = self.prepare(request)?;

        let mut response =
            match tokio::time::timeout(self.header_timeout, client.request(request)).await {
                Err(_elapsed) => {
                    return Err(TransportError::Timeout {
                        server: self.server_display.clone(),
                    });
                }
                Ok(Err(error)) => {
                    let error = classify(&error, &self.server_display);
                    tracing::debug!(server = %self.server_display, %error, "request failed");
                    return Err(error);
                }
                Ok(Ok(response)) => response,
            };
        if upgrade && response.status() == StatusCode::SWITCHING_PROTOCOLS {
            let connection = hyper::upgrade::on(&mut response).await.map_err(|_| {
                TransportError::ConnectionLost {
                    server: self.server_display.clone(),
                    reason: String::from("the connection closed while it was upgraded"),
                }
            })?;
            response
                .extensions_mut()
                .insert(UpgradedIo::new(TokioIo::new(connection)));
        }
        Ok(response.map(body_stream))
    }

    /// The client for `identity`: the plain one, or the one of this client
    /// certificate, rebuilt when a newer credentials serial brings a new certificate.
    fn client_for(
        &self,
        identity: Option<ClientIdentityInUse>,
    ) -> Result<HttpClient, TransportError> {
        let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(identity) = identity else {
            return Ok(clients.plain.clone());
        };
        if let Some((serial, client)) = &clients.with_identity
            && *serial >= identity.serial
        {
            return Ok(client.clone());
        }
        let client = self
            .connect
            .build_client(Some(&identity.identity), Versions::All)?;
        tracing::debug!(
            server = %self.server_display,
            serial = identity.serial,
            "new client certificate, TLS connector rebuilt"
        );
        clients.with_identity = Some((identity.serial, client.clone()));
        Ok(client)
    }

    /// The request as hyper sends it: absolute URI, user agent, body.
    fn prepare(&self, request: ApiRequest) -> Result<http::Request<Full<Bytes>>, TransportError> {
        let (mut parts, body) = request.into_parts();
        if parts.uri.scheme().is_some() || parts.uri.authority().is_some() {
            return Err(TransportError::InvalidRequest {
                reason: String::from("the request URI must be a path and query only"),
            });
        }
        let path_and_query = parts
            .uri
            .path_and_query()
            .map(PathAndQuery::as_str)
            .unwrap_or("/");
        parts.uri = format!("{}{}", self.server, path_and_query)
            .parse()
            .map_err(|_| TransportError::InvalidRequest {
                reason: String::from("the request path is not valid"),
            })?;
        parts
            .headers
            .entry(header::USER_AGENT)
            .or_insert_with(|| self.user_agent.clone());
        Ok(http::Request::from_parts(
            parts,
            Full::new(Bytes::from(body)),
        ))
    }
}

/// The HTTP versions a client offers to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Versions {
    /// HTTP/2, else HTTP/1.1.
    All,
    /// HTTP/1.1 only.
    Http1,
}

/// How connections of one transport are made (everything but the client certificate).
struct ConnectSettings {
    tls: TlsSettings,
    proxy: ProxyRoute,
    connect_timeout: Duration,
}

impl ConnectSettings {
    /// A pooled client: TCP (through the proxy, if any), then TLS with `identity`.
    fn build_client(
        &self,
        identity: Option<&ClientIdentity>,
        versions: Versions,
    ) -> Result<HttpClient, TransportError> {
        let config = self.tls.client_config(identity)?;
        let mut tcp = HttpConnector::new();
        tcp.enforce_http(false);
        tcp.set_nodelay(true);
        let base = match &self.proxy {
            ProxyRoute::Direct => BaseConnector::Direct(tcp),
            ProxyRoute::HttpConnect {
                proxy,
                authorization,
            } => {
                let tunnel = Tunnel::new(proxy.clone(), tcp);
                BaseConnector::Tunnel(match authorization {
                    Some(value) => tunnel.with_auth(value.clone()),
                    None => tunnel,
                })
            }
            ProxyRoute::Socks5 { proxy, credentials } => {
                let socks = SocksV5::new(proxy.clone(), tcp);
                BaseConnector::Socks(match credentials {
                    Some(credentials) => {
                        let (user, password) = expose_socks_credentials(credentials);
                        socks.with_auth(user, password)
                    }
                    None => socks,
                })
            }
        };
        let builder = HttpsConnectorBuilder::new()
            .with_tls_config(config)
            .https_or_http();
        let builder = match self.tls.server_name() {
            Some(name) => {
                builder.with_server_name_resolver(FixedServerNameResolver::new(name.clone()))
            }
            None => builder,
        };
        let inner = match versions {
            Versions::All => builder.enable_all_versions().wrap_connector(base),
            Versions::Http1 => builder.enable_http1().wrap_connector(base),
        };
        let connector = Connector {
            inner,
            timeout: self.connect_timeout,
        };
        Ok(Client::builder(TokioExecutor::new())
            .timer(TokioTimer::new())
            .pool_timer(TokioTimer::new())
            .http2_keep_alive_interval(HTTP2_KEEP_ALIVE_INTERVAL)
            .http2_keep_alive_timeout(HTTP2_KEEP_ALIVE_TIMEOUT)
            .build(connector))
    }
}

/// The service of [`Shared`], wrapped by the auth layer.
#[derive(Clone)]
pub(crate) struct HyperService {
    shared: Arc<Shared>,
}

impl HyperService {
    /// The service of `shared`.
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        HyperService { shared }
    }
}

impl Service<ApiRequest> for HyperService {
    type Response = ApiResponse;
    type Error = TransportError;
    type Future = BoxFuture<'static, Result<ApiResponse, TransportError>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: ApiRequest) -> Self::Future {
        let shared = Arc::clone(&self.shared);
        Box::pin(async move { shared.send(request).await })
    }
}

/// The hyper body as a [`BodyStream`]: data frames only (trailers are dropped); an
/// error ends the stream with [`TransportError::BodyInterrupted`].
fn body_stream(body: Incoming) -> BodyStream {
    BodyStream::new(stream::unfold(Some(body), |state| async move {
        let mut body = state?;
        loop {
            match body.frame().await {
                None => return None,
                Some(Err(_)) => return Some((Err(TransportError::BodyInterrupted), None)),
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data()
                        && !data.is_empty()
                    {
                        return Some((Ok(data), Some(body)));
                    }
                }
            }
        }
    }))
}

/// A TCP connection to the server, direct or through a proxy.
#[derive(Clone)]
enum BaseConnector {
    Direct(HttpConnector),
    Tunnel(Tunnel<HttpConnector>),
    Socks(SocksV5<HttpConnector>),
}

type TcpIo = TokioIo<TcpStream>;

impl Service<Uri> for BaseConnector {
    type Response = TcpIo;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<TcpIo, BoxError>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match self {
            BaseConnector::Direct(connector) => connector.poll_ready(context).map_err(Into::into),
            BaseConnector::Tunnel(connector) => connector
                .poll_ready(context)
                .map_err(|error| proxy_error(&error)),
            BaseConnector::Socks(connector) => connector
                .poll_ready(context)
                .map_err(|error| proxy_error(&error)),
        }
    }

    fn call(&mut self, destination: Uri) -> Self::Future {
        match self {
            BaseConnector::Direct(connector) => {
                let connecting = connector.call(destination);
                Box::pin(async move { connecting.await.map_err(Into::into) })
            }
            BaseConnector::Tunnel(connector) => {
                let connecting = connector.call(destination);
                Box::pin(async move { connecting.await.map_err(|error| proxy_error(&error)) })
            }
            BaseConnector::Socks(connector) => {
                let connecting = connector.call(destination);
                Box::pin(async move { connecting.await.map_err(|error| proxy_error(&error)) })
            }
        }
    }
}

/// A proxy error, reduced to its fixed top-level text.
fn proxy_error(error: &dyn std::error::Error) -> BoxError {
    Box::new(ProxyFailure::from_error(error))
}

/// The TLS connector with one timeout over TCP, proxy and TLS handshakes.
#[derive(Clone)]
struct Connector {
    inner: HttpsConnector<BaseConnector>,
    timeout: Duration,
}

impl Service<Uri> for Connector {
    type Response = MaybeHttpsStream<TcpIo>;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, BoxError>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, destination: Uri) -> Self::Future {
        let connecting = self.inner.call(destination);
        let timeout = self.timeout;
        Box::pin(async move {
            match tokio::time::timeout(timeout, connecting).await {
                Ok(result) => result,
                Err(_elapsed) => Err(Box::new(ConnectTimedOut) as BoxError),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::TlsVerification;

    fn insecure(server: &str) -> ClusterTarget {
        let mut target = ClusterTarget::new(server);
        target.tls_verification = TlsVerification::InsecureSkipVerify;
        target
    }

    #[test]
    fn request_paths_are_appended_to_the_server_prefix() {
        let shared = Shared::new(
            &insecure("https://rancher.test/k8s/clusters/c-abc"),
            &TransportOptions::default(),
        );
        let Ok(shared) = shared else {
            panic!("the transport must build");
        };
        let request = http::Request::get("/api/v1/pods?limit=500")
            .body(Vec::new())
            .unwrap_or_default();
        let prepared = shared.prepare(request).ok();
        assert_eq!(
            prepared.as_ref().map(|request| request.uri().to_string()),
            Some(String::from(
                "https://rancher.test/k8s/clusters/c-abc/api/v1/pods?limit=500"
            ))
        );
        assert!(
            prepared
                .and_then(|request| request.headers().get(header::USER_AGENT).cloned())
                .is_some()
        );

        let absolute = http::Request::get("https://elsewhere.test/api")
            .body(Vec::new())
            .unwrap_or_default();
        assert!(matches!(
            shared.prepare(absolute),
            Err(TransportError::InvalidRequest { .. })
        ));
    }

    #[test]
    fn invalid_server_urls_are_refused() {
        for server in ["k8s.test:6443", "ftp://k8s.test", "not a url"] {
            assert!(
                matches!(
                    Shared::new(&insecure(server), &TransportOptions::default()),
                    Err(TransportError::InvalidRequest { .. })
                ),
                "{server}"
            );
        }
    }
}
