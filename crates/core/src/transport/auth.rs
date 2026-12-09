//! The auth layer: a tower `Layer` that adds the credentials of
//! the context to each request and handles a 401 with one refresh.
//!
//! - The bearer token goes in `Authorization: Bearer …`, marked sensitive (hyper and
//!   any `Debug` of the headers then hide it). An `Authorization` header set by the
//!   caller is dropped.
//! - The client certificate goes to the inner service as a request extension
//!   ([`ClientIdentityInUse`]); the hyper service rebuilds its TLS connector when the
//!   serial changes.
//! - On a 401 the layer resends the request once; the second answer is returned as it
//!   is, 401 included. If the credentials changed since the first attempt (another
//!   request already refreshed them: their serial is different), the resend uses them
//!   as they are. Otherwise the layer first calls `refresh(RefreshReason::Unauthorized)`.
//!   So many requests that fail together with the same expired token run one refresh
//!   (an exec plugin runs once), even when their 401s arrive one after the other.

use std::sync::Arc;
use std::task::{Context, Poll};

use http::{HeaderValue, StatusCode, header};
use secrecy::ExposeSecret;
use secrecy::zeroize::Zeroizing;
use tower::{Layer, Service, ServiceExt};

use crate::live::{
    ApiRequest, ApiResponse, BoxFuture, ClientIdentity, CredentialSource, Credentials,
    RefreshReason, TransportError,
};

/// The client certificate a request must be sent with, and the credentials serial it
/// comes from. Inserted by [`AuthService`], read by the hyper service.
#[derive(Debug, Clone)]
pub(crate) struct ClientIdentityInUse {
    /// [`Credentials::serial`].
    pub(crate) serial: u64,
    /// The certificate and key.
    pub(crate) identity: ClientIdentity,
}

/// Adds the credentials of a [`CredentialSource`] to every request.
#[derive(Clone)]
pub(crate) struct AuthLayer {
    credentials: Arc<dyn CredentialSource>,
}

impl AuthLayer {
    /// A layer that takes its credentials from `credentials`.
    pub(crate) fn new(credentials: Arc<dyn CredentialSource>) -> Self {
        AuthLayer { credentials }
    }
}

impl<S> Layer<S> for AuthLayer {
    type Service = AuthService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthService {
            inner,
            credentials: Arc::clone(&self.credentials),
        }
    }
}

/// The service built by [`AuthLayer`].
#[derive(Clone)]
pub(crate) struct AuthService<S> {
    inner: S,
    credentials: Arc<dyn CredentialSource>,
}

impl<S> Service<ApiRequest> for AuthService<S>
where
    S: Service<ApiRequest, Response = ApiResponse, Error = TransportError> + Clone + Send + 'static,
    S::Future: Send,
{
    type Response = ApiResponse;
    type Error = TransportError;
    type Future = BoxFuture<'static, Result<ApiResponse, TransportError>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // Each call drives a clone of the inner service with `oneshot`, which waits for
        // its readiness.
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: ApiRequest) -> Self::Future {
        let inner = self.inner.clone();
        let credentials = Arc::clone(&self.credentials);
        Box::pin(async move {
            let current = credentials.current().await?;
            let copy = copy_request(&request);
            let response = inner.clone().oneshot(authorize(request, &current)?).await?;
            if response.status() != StatusCode::UNAUTHORIZED {
                return Ok(response);
            }
            drop(response);
            let latest = credentials.current().await?;
            let renewed = if latest.serial != current.serial {
                tracing::debug!("the API server answered 401, credentials already renewed");
                latest
            } else {
                tracing::debug!("the API server answered 401, refreshing the credentials once");
                credentials.refresh(RefreshReason::Unauthorized).await?
            };
            inner.oneshot(authorize(copy, &renewed)?).await
        })
    }
}

/// `request` with the credentials: the bearer header and the client identity
/// extension.
fn authorize(
    mut request: ApiRequest,
    credentials: &Credentials,
) -> Result<ApiRequest, TransportError> {
    request.headers_mut().remove(header::AUTHORIZATION);
    request.extensions_mut().remove::<ClientIdentityInUse>();
    if let Some(token) = &credentials.bearer {
        let token = token.expose_secret();
        let mut text = Zeroizing::new(Vec::with_capacity("Bearer ".len() + token.len()));
        text.extend_from_slice(b"Bearer ");
        text.extend_from_slice(token.as_bytes());
        let mut value =
            HeaderValue::from_bytes(&text).map_err(|_| TransportError::InvalidRequest {
                reason: String::from("the bearer token is not a valid header value"),
            })?;
        value.set_sensitive(true);
        request.headers_mut().insert(header::AUTHORIZATION, value);
    }
    if let Some(identity) = &credentials.client_identity {
        request.extensions_mut().insert(ClientIdentityInUse {
            serial: credentials.serial,
            identity: identity.clone(),
        });
    }
    Ok(request)
}

/// A copy of `request` for a resend (extensions are not copied: [`authorize`] adds
/// them again).
fn copy_request(request: &ApiRequest) -> ApiRequest {
    let mut copy = http::Request::new(request.body().clone());
    *copy.method_mut() = request.method().clone();
    *copy.uri_mut() = request.uri().clone();
    *copy.version_mut() = request.version();
    *copy.headers_mut() = request.headers().clone();
    copy
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use secrecy::SecretString;
    use tokio::sync::watch;

    use super::*;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
    use crate::live::{ApiTransport, AuthError, AuthProgress, StaticCredentialSource};

    /// The fake server as the inner service.
    #[derive(Clone)]
    struct FakeService(FakeApiServer);

    impl Service<ApiRequest> for FakeService {
        type Response = ApiResponse;
        type Error = TransportError;
        type Future = BoxFuture<'static, Result<ApiResponse, TransportError>>;

        fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: ApiRequest) -> Self::Future {
            let server = self.0.clone();
            Box::pin(async move {
                assert!(
                    request
                        .headers()
                        .get(header::AUTHORIZATION)
                        .is_none_or(HeaderValue::is_sensitive),
                    "the Authorization header must be marked sensitive"
                );
                server.send(request).await
            })
        }
    }

    /// A source that gives `tokens` in order: `current` the first one, each refresh the
    /// next one (with the next serial); or a failure on refresh.
    struct SequenceSource {
        tokens: Mutex<Vec<&'static str>>,
        serial: Mutex<u64>,
        refresh_error: Option<AuthError>,
        refreshes: Mutex<Vec<RefreshReason>>,
        progress: watch::Sender<AuthProgress>,
    }

    impl SequenceSource {
        fn new(tokens: Vec<&'static str>, refresh_error: Option<AuthError>) -> Arc<Self> {
            Arc::new(SequenceSource {
                tokens: Mutex::new(tokens),
                serial: Mutex::new(1),
                refresh_error,
                refreshes: Mutex::new(Vec::new()),
                progress: watch::channel(AuthProgress::Idle).0,
            })
        }

        fn credentials(&self) -> Credentials {
            let tokens = self.tokens.lock().unwrap();
            let mut credentials = Credentials::bearer(tokens[0]);
            credentials.serial = *self.serial.lock().unwrap();
            credentials
        }
    }

    impl CredentialSource for SequenceSource {
        fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
            let credentials = self.credentials();
            Box::pin(async move { Ok(credentials) })
        }

        fn refresh(&self, reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
            self.refreshes.lock().unwrap().push(reason);
            if let Some(error) = self.refresh_error.clone() {
                return Box::pin(async move { Err(error) });
            }
            self.tokens.lock().unwrap().remove(0);
            *self.serial.lock().unwrap() += 1;
            let credentials = self.credentials();
            Box::pin(async move { Ok(credentials) })
        }

        fn cancel(&self) {}

        fn progress(&self) -> watch::Receiver<AuthProgress> {
            self.progress.subscribe()
        }
    }

    fn get(path: &str) -> ApiRequest {
        http::Request::get(path)
            .header(header::ACCEPT, "application/json")
            .body(Vec::new())
            .unwrap()
    }

    fn service(
        server: &FakeApiServer,
        source: Arc<dyn CredentialSource>,
    ) -> AuthService<FakeService> {
        AuthLayer::new(source).layer(FakeService(server.clone()))
    }

    #[tokio::test(start_paused = true)]
    async fn the_bearer_token_is_added_and_a_caller_header_is_dropped() {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get("/version"), FakeResponse::json(200, "{}"));
        let source = Arc::new(StaticCredentialSource::new(Credentials::bearer(
            "witness-token",
        )));
        let mut request = get("/version");
        request.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer caller-token"),
        );
        let response = service(&server, source).oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].bearer_is("witness-token"));
        assert_eq!(requests[0].accept(), Some("application/json"));
        assert!(server.unmatched().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn anonymous_requests_have_no_authorization() {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get("/version"), FakeResponse::json(200, "{}"));
        let source = Arc::new(StaticCredentialSource::anonymous());
        service(&server, source)
            .oneshot(get("/version"))
            .await
            .unwrap();
        assert!(!server.requests()[0].has_authorization());
    }

    #[tokio::test(start_paused = true)]
    async fn a_401_refreshes_once_and_resends() {
        let server = FakeApiServer::new();
        server
            .on(RouteMatch::get("/api/v1/pods"), FakeResponse::status(401))
            .on(
                RouteMatch::get("/api/v1/pods"),
                FakeResponse::json(200, "{}"),
            );
        let source = SequenceSource::new(vec!["old-token", "new-token"], None);
        let response = service(&server, source.clone())
            .oneshot(get("/api/v1/pods"))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].bearer_is("old-token"));
        assert!(requests[1].bearer_is("new-token"));
        assert_eq!(
            *source.refreshes.lock().unwrap(),
            [RefreshReason::Unauthorized]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_401s_with_the_same_token_refresh_once() {
        let server = FakeApiServer::new();
        // Both requests leave with the old token (each 401 takes a while). The second
        // 401 arrives after the first request already refreshed the credentials.
        server
            .on(
                RouteMatch::get("/api/v1/pods"),
                FakeResponse::status(401).delay(std::time::Duration::from_secs(1)),
            )
            .always(
                RouteMatch::get("/api/v1/pods"),
                FakeResponse::json(200, "{}"),
            )
            .on(
                RouteMatch::get("/api/v1/secrets"),
                FakeResponse::status(401).delay(std::time::Duration::from_secs(2)),
            )
            .always(
                RouteMatch::get("/api/v1/secrets"),
                FakeResponse::json(200, "{}"),
            );
        let source = SequenceSource::new(vec!["old-token", "new-token", "newer-token"], None);
        let pods = service(&server, source.clone()).oneshot(get("/api/v1/pods"));
        let secrets = service(&server, source.clone()).oneshot(get("/api/v1/secrets"));
        let (pods, secrets) = tokio::join!(pods, secrets);
        assert_eq!(pods.unwrap().status(), 200);
        assert_eq!(secrets.unwrap().status(), 200);
        assert_eq!(
            *source.refreshes.lock().unwrap(),
            [RefreshReason::Unauthorized]
        );
        for path in ["/api/v1/pods", "/api/v1/secrets"] {
            let requests = server.requests_to(path);
            assert_eq!(requests.len(), 2, "{path}");
            assert!(requests[0].bearer_is("old-token"), "{path}");
            assert!(requests[1].bearer_is("new-token"), "{path}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_401_is_returned_as_is() {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get("/api/v1/pods"), FakeResponse::status(401));
        let source = SequenceSource::new(vec!["a", "b"], None);
        let response = service(&server, source.clone())
            .oneshot(get("/api/v1/pods"))
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
        assert_eq!(server.requests().len(), 2);
        assert_eq!(source.refreshes.lock().unwrap().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_refresh_is_a_credentials_error() {
        let server = FakeApiServer::new();
        server.always(RouteMatch::get("/api/v1/pods"), FakeResponse::status(401));
        let failure = AuthError::PluginNotApproved {
            plugin: String::from("aws"),
        };
        let source = SequenceSource::new(vec!["a"], Some(failure.clone()));
        let error = service(&server, source)
            .oneshot(get("/api/v1/pods"))
            .await
            .err();
        assert_eq!(error, Some(TransportError::Credentials(failure)));
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn other_statuses_are_returned_without_refresh() {
        let server = FakeApiServer::new();
        server
            .on(
                RouteMatch::get("/api/v1/pods"),
                FakeResponse::kube_status(429, "TooManyRequests", "slow down")
                    .retry_after_seconds(7),
            )
            .on(
                RouteMatch::get("/api/v1/secrets"),
                FakeResponse::kube_status(403, "Forbidden", "no"),
            );
        let source = SequenceSource::new(vec!["a"], None);
        let throttled = service(&server, source.clone())
            .oneshot(get("/api/v1/pods"))
            .await
            .unwrap();
        assert_eq!(throttled.status(), 429);
        assert_eq!(
            crate::live::retry_after(throttled.headers(), 0),
            Some(std::time::Duration::from_secs(7))
        );
        let forbidden = service(&server, source.clone())
            .oneshot(get("/api/v1/secrets"))
            .await
            .unwrap();
        assert_eq!(forbidden.status(), 403);
        assert!(source.refreshes.lock().unwrap().is_empty());
    }

    #[test]
    fn the_client_identity_travels_as_an_extension() {
        let mut credentials = Credentials::anonymous();
        credentials.serial = 4;
        credentials.client_identity = Some(ClientIdentity {
            certificate_pem: SecretString::from("cert"),
            key_pem: SecretString::from("key"),
        });
        let request = authorize(get("/version"), &credentials).unwrap();
        assert_eq!(
            request
                .extensions()
                .get::<ClientIdentityInUse>()
                .map(|identity| identity.serial),
            Some(4)
        );
        assert!(request.headers().get(header::AUTHORIZATION).is_none());
    }
}
