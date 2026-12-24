//! The hyper + rustls transport against local HTTPS servers on `127.0.0.1`: trust
//! anchors, client certificates and their rotation, bearer tokens and the 401 refresh,
//! proxies, timeouts and `Retry-After`.
//!
//! Real sockets and threads: these tests use the real tokio clock (a paused clock would
//! fire the transport timeouts while the threads work).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod transport_support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::{StatusCode, header};
use kd_api::Code;
use kd_core::live::{
    ApiRequest, ApiTransport, AuthError, AuthProgress, BoxFuture, CaBundle, ClientIdentity,
    ClusterTarget, CredentialSource, Credentials, HasCode, ProxyEnv, ProxyUrl, RefreshReason,
    StaticCredentialSource, TlsVerification, TransportError, TrustAnchors, UpgradedIo,
    code_for_status, retry_after,
};
use kd_core::transport::{HyperTransport, TransportOptions};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use transport_support::{
    ConnectProxy, PROXIED_HOST, Reply, ReplyBody, ServerSetup, TlsServer, certificate_der,
    closed_port, fixture, fixture_text, silent_server,
};

/// A target for `server` that trusts the test server CA.
fn target(server: &str) -> ClusterTarget {
    let mut target = ClusterTarget::new(server);
    target.trust = TrustAnchors::Bundle(CaBundle::from_pem(fixture("server-ca.pem")));
    target
}

fn options() -> TransportOptions {
    TransportOptions {
        connect_timeout: Duration::from_secs(5),
        header_timeout: Duration::from_secs(5),
        ..TransportOptions::default()
    }
}

fn transport(target: ClusterTarget, credentials: Credentials) -> HyperTransport {
    HyperTransport::new(
        target,
        Arc::new(StaticCredentialSource::new(credentials)),
        options(),
    )
    .unwrap()
}

fn get(path: &str) -> ApiRequest {
    http::Request::get(path)
        .header(header::ACCEPT, "application/json")
        .body(Vec::new())
        .unwrap()
}

/// Sends a GET and reads the whole body, so that the connection goes back to the pool.
async fn get_and_read(transport: &HyperTransport, path: &str) -> StatusCode {
    let response = transport.send(get(path)).await.unwrap();
    let status = response.status();
    response.into_body().collect_limited(1 << 20).await.unwrap();
    status
}

fn identity(name: &str) -> ClientIdentity {
    ClientIdentity {
        certificate_pem: SecretString::from(fixture_text(&format!("{name}.pem"))),
        key_pem: SecretString::from(fixture_text(&format!("{name}-key.pem"))),
    }
}

fn ok_server() -> TlsServer {
    TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(200, r#"{"kind":"Status"}"#)
    })
}

#[tokio::test]
async fn the_bearer_token_reaches_the_server_with_the_path_prefix() {
    let server = ok_server();
    let transport = transport(
        target(&format!("{}/k8s/clusters/c-abc/", server.url())),
        Credentials::bearer("witness-token"),
    );
    let response = transport.send(get("/api/v1/pods?limit=500")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect_limited(1024).await.unwrap();
    assert_eq!(&body[..], br#"{"kind":"Status"}"#);

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "GET");
    assert_eq!(request.target, "/k8s/clusters/c-abc/api/v1/pods?limit=500");
    assert_eq!(
        request.header("authorization"),
        Some("Bearer witness-token")
    );
    assert_eq!(request.header("accept"), Some("application/json"));
    assert!(
        request
            .header("user-agent")
            .is_some_and(|agent| agent.starts_with("kubetaro/"))
    );
    assert_eq!(
        request.header("host"),
        Some(&*format!("127.0.0.1:{}", server.port))
    );
    assert!(request.client_certificate.is_none());

    // ALPN offers HTTP/2 first; this server picks HTTP/1.1.
    let hellos = server.hellos();
    assert_eq!(hellos[0].alpn, ["h2", "http/1.1"]);
}

#[tokio::test]
async fn connections_are_pooled_and_requests_run_concurrently() {
    let server = TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(200, "{}").delay(Duration::from_millis(300))
    });
    let transport = Arc::new(transport(target(&server.url()), Credentials::anonymous()));
    let started = Instant::now();
    let mut tasks = Vec::new();
    for index in 0..6 {
        let transport = Arc::clone(&transport);
        tasks.push(tokio::spawn(async move {
            let response = transport
                .send(get(&format!("/api/v1/namespaces/ns-{index}/pods")))
                .await?;
            let status = response.status();
            // A connection goes back to the pool once its body was read.
            response.into_body().collect_limited(1024).await?;
            Ok::<_, TransportError>(status)
        }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap(), Ok(StatusCode::OK));
    }
    // Six requests of 300 ms each, at the same time.
    assert!(
        started.elapsed() < Duration::from_millis(1_500),
        "{:?}",
        started.elapsed()
    );
    for request in server.requests() {
        assert!(request.header("authorization").is_none());
    }

    // Kept-alive connections are reused.
    let before = server.hellos().len();
    transport.send(get("/version")).await.unwrap();
    assert_eq!(server.hellos().len(), before);
}

#[tokio::test]
async fn an_untrusted_server_certificate_is_a_tls_error() {
    let server = ok_server();
    let mut target = target(&server.url());
    target.trust = TrustAnchors::Bundle(CaBundle::from_pem(fixture("other-ca.pem")));
    let transport = transport(target, Credentials::bearer("witness-token"));
    let error = transport.send(get("/version")).await.err().unwrap();
    let TransportError::Tls {
        server: shown,
        reason,
    } = &error
    else {
        panic!("expected a TLS error, got {error:?}");
    };
    assert_eq!(shown, &server.url());
    assert!(reason.contains("trusted"), "{reason}");
    assert_eq!(error.code(), Code::AuthTlsFailed);
    assert!(!format!("{error:?}").contains("witness"));
    // The token is never sent to a server that failed verification.
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn tls_server_name_replaces_the_host_for_sni_and_verification() {
    let server = TlsServer::start(
        ServerSetup {
            certificate: "named-server.pem",
            key: "named-server-key.pem",
            client_ca: None,
        },
        |_| Reply::json(200, "{}"),
    );

    let without = transport(target(&server.url()), Credentials::anonymous());
    let error = without.send(get("/version")).await.err();
    assert!(
        matches!(&error, Some(TransportError::Tls { reason, .. }) if reason.contains("name")),
        "{error:?}"
    );

    let mut named = target(&server.url());
    named.tls_server_name = Some(String::from("api.k8s.test"));
    let with = transport(named, Credentials::anonymous());
    assert_eq!(with.send(get("/version")).await.unwrap().status(), 200);
    assert!(
        server
            .hellos()
            .iter()
            .any(|hello| hello.server_name.as_deref() == Some("api.k8s.test"))
    );
}

#[tokio::test]
async fn insecure_skip_tls_verify_accepts_any_certificate() {
    let server = ok_server();
    let mut target = ClusterTarget::new(server.url());
    target.tls_verification = TlsVerification::InsecureSkipVerify;
    assert!(target.is_insecure());
    let transport = transport(target, Credentials::anonymous());
    assert_eq!(transport.send(get("/version")).await.unwrap().status(), 200);
}

#[tokio::test]
async fn a_client_certificate_authenticates_and_is_required() {
    let server = TlsServer::start(
        ServerSetup {
            client_ca: Some("client-ca.pem"),
            ..ServerSetup::default()
        },
        |_| Reply::json(200, "{}"),
    );
    let mut credentials = Credentials::anonymous();
    credentials.client_identity = Some(identity("client"));
    let transport = transport(target(&server.url()), credentials);
    assert_eq!(transport.send(get("/version")).await.unwrap().status(), 200);
    let requests = server.requests();
    assert_eq!(
        requests[0].client_certificate.as_deref(),
        Some(&*certificate_der("client.pem"))
    );
    assert!(requests[0].header("authorization").is_none());

    let anonymous = self::transport(target(&server.url()), Credentials::anonymous());
    let error = anonymous.send(get("/version")).await.err();
    assert!(
        matches!(&error, Some(TransportError::Tls { .. })),
        "a server that requires a client certificate refuses the handshake: {error:?}"
    );
}

/// A source whose credentials the test replaces; counts the refreshes.
struct SwitchableSource {
    credentials: Mutex<Credentials>,
    after_refresh: Mutex<Option<Credentials>>,
    refreshes: Mutex<Vec<RefreshReason>>,
    progress: watch::Sender<AuthProgress>,
}

impl SwitchableSource {
    fn new(credentials: Credentials) -> Arc<Self> {
        Arc::new(SwitchableSource {
            credentials: Mutex::new(credentials),
            after_refresh: Mutex::new(None),
            refreshes: Mutex::new(Vec::new()),
            progress: watch::channel(AuthProgress::Idle).0,
        })
    }

    fn set(&self, credentials: Credentials) {
        *self.credentials.lock().unwrap() = credentials;
    }
}

impl CredentialSource for SwitchableSource {
    fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        let credentials = self.credentials.lock().unwrap().clone();
        Box::pin(async move { Ok(credentials) })
    }

    fn refresh(&self, reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        self.refreshes.lock().unwrap().push(reason);
        if let Some(next) = self.after_refresh.lock().unwrap().take() {
            self.set(next);
        }
        self.current()
    }

    fn cancel(&self) {}

    fn progress(&self) -> watch::Receiver<AuthProgress> {
        self.progress.subscribe()
    }
}

#[tokio::test]
async fn a_rotated_client_certificate_rebuilds_the_tls_connector() {
    let server = TlsServer::start(
        ServerSetup {
            client_ca: Some("client-ca.pem"),
            ..ServerSetup::default()
        },
        |_| Reply::json(200, "{}"),
    );
    let mut first = Credentials::anonymous();
    first.client_identity = Some(identity("client"));
    first.serial = 1;
    let source = SwitchableSource::new(first.clone());
    let transport = HyperTransport::new(target(&server.url()), source.clone(), options()).unwrap();

    assert_eq!(get_and_read(&transport, "/version").await, 200);
    // Same serial: the pooled connection is reused, no new handshake.
    assert_eq!(get_and_read(&transport, "/version").await, 200);
    assert_eq!(server.hellos().len(), 1);

    let mut rotated = first;
    rotated.client_identity = Some(identity("rotated-client"));
    rotated.serial = 2;
    source.set(rotated);
    assert_eq!(get_and_read(&transport, "/version").await, 200);

    let certificates: Vec<_> = server
        .requests()
        .into_iter()
        .map(|request| request.client_certificate)
        .collect();
    let first_der = certificate_der("client.pem");
    let rotated_der = certificate_der("rotated-client.pem");
    assert_eq!(
        certificates,
        [Some(first_der.clone()), Some(first_der), Some(rotated_der)]
    );
    assert_eq!(server.hellos().len(), 2);
}

#[tokio::test]
async fn a_401_refreshes_the_token_once_over_the_network() {
    let server = TlsServer::start(ServerSetup::default(), |request| {
        if request.header("authorization") == Some("Bearer new-token") {
            Reply::json(200, "{}")
        } else {
            Reply::json(401, r#"{"kind":"Status","code":401}"#)
        }
    });
    let source = SwitchableSource::new(Credentials::bearer("old-token"));
    *source.after_refresh.lock().unwrap() = Some(Credentials::bearer("new-token"));
    let transport = HyperTransport::new(target(&server.url()), source.clone(), options()).unwrap();
    let response = transport.send(get("/api/v1/pods")).await.unwrap();
    assert_eq!(response.status(), 200);
    let tokens: Vec<_> = server
        .requests()
        .iter()
        .map(|request| request.header("authorization").map(str::to_string))
        .collect();
    assert_eq!(
        tokens,
        [
            Some(String::from("Bearer old-token")),
            Some(String::from("Bearer new-token"))
        ]
    );
    assert_eq!(
        *source.refreshes.lock().unwrap(),
        [RefreshReason::Unauthorized]
    );

    // A token that stays refused: the second 401 comes back, after one refresh.
    let refused = SwitchableSource::new(Credentials::bearer("bad-token"));
    let transport = HyperTransport::new(target(&server.url()), refused.clone(), options()).unwrap();
    let response = transport.send(get("/api/v1/pods")).await.unwrap();
    assert_eq!(response.status(), 401);
    assert_eq!(
        code_for_status(response.status()),
        Some(Code::AuthUnauthorized)
    );
    assert_eq!(refused.refreshes.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_429_comes_back_with_its_retry_after() {
    let server = TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(429, r#"{"kind":"Status","code":429}"#).header("retry-after", "7")
    });
    let transport = transport(target(&server.url()), Credentials::bearer("t"));
    let response = transport.send(get("/api/v1/pods")).await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        code_for_status(response.status()),
        Some(Code::WatchThrottled)
    );
    assert_eq!(
        retry_after(response.headers(), 0),
        Some(Duration::from_secs(7))
    );
    // The transport does not retry by itself: the caller waits at least Retry-After.
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn a_streamed_body_is_read_line_by_line() {
    let server = TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(200, "").body(ReplyBody::Chunked(vec![
            (Duration::ZERO, br#"{"type":"ADDED","object":{}}"#.to_vec()),
            (Duration::from_millis(100), b"\n{\"type\":\"MOD".to_vec()),
            (
                Duration::from_millis(100),
                b"IFIED\",\"object\":{}}\n".to_vec(),
            ),
        ]))
    });
    let transport = transport(target(&server.url()), Credentials::anonymous());
    let mut body = transport
        .send(get("/api/v1/pods?watch=true"))
        .await
        .unwrap()
        .into_body();
    let mut lines = Vec::new();
    while let Some(line) = body.next_line(1024).await {
        lines.push(String::from_utf8(line.unwrap().to_vec()).unwrap());
    }
    assert_eq!(
        lines,
        [
            r#"{"type":"ADDED","object":{}}"#,
            r#"{"type":"MODIFIED","object":{}}"#
        ]
    );
}

#[tokio::test]
async fn a_cut_body_is_interrupted() {
    let server = TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(200, "").body(ReplyBody::Truncated {
            declared: 100,
            sent: b"{\"kind\":".to_vec(),
        })
    });
    let transport = transport(target(&server.url()), Credentials::anonymous());
    let body = transport
        .send(get("/api/v1/pods"))
        .await
        .unwrap()
        .into_body();
    assert_eq!(
        body.collect_limited(1024).await,
        Err(TransportError::BodyInterrupted)
    );
}

#[tokio::test]
async fn unreachable_and_silent_servers_fail_with_their_codes() {
    let refused = transport(
        target(&format!("https://127.0.0.1:{}", closed_port())),
        Credentials::anonymous(),
    );
    let error = refused.send(get("/version")).await.err().unwrap();
    assert!(
        matches!(&error, TransportError::Unreachable { reason, .. } if reason == "connection refused"),
        "{error:?}"
    );
    assert_eq!(error.code(), Code::WatchUnreachable);

    // Accepts TCP, never answers the TLS handshake: the connect timeout fires.
    let silent = format!("https://127.0.0.1:{}", silent_server());
    let transport = HyperTransport::new(
        target(&silent),
        Arc::new(StaticCredentialSource::anonymous()),
        TransportOptions {
            connect_timeout: Duration::from_millis(300),
            ..options()
        },
    )
    .unwrap();
    let error = transport.send(get("/version")).await.err();
    assert_eq!(error, Some(TransportError::Timeout { server: silent }));
}

#[tokio::test]
async fn a_connection_lost_after_the_request_may_have_reached_the_server() {
    // The server reads the request, then closes the connection without an answer.
    let server = TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(200, "").body(ReplyBody::HangUp)
    });
    let lost = transport(target(&server.url()), Credentials::anonymous());
    let error = lost.send(get("/version")).await.err().unwrap();
    assert!(
        matches!(&error, TransportError::ConnectionLost { .. }),
        "{error:?}"
    );
    assert!(error.may_have_reached_server(), "{error:?}");
    assert_eq!(error.code(), Code::WatchUnreachable);
    assert_eq!(server.requests().len(), 1);

    // Refused while connecting: nothing was sent.
    let refused = transport(
        target(&format!("https://127.0.0.1:{}", closed_port())),
        Credentials::anonymous(),
    );
    let error = refused.send(get("/version")).await.err().unwrap();
    assert!(!error.may_have_reached_server(), "{error:?}");
}

#[tokio::test]
async fn slow_response_headers_hit_the_header_timeout() {
    let server = TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(200, "{}").delay(Duration::from_secs(3))
    });
    let transport = HyperTransport::new(
        target(&server.url()),
        Arc::new(StaticCredentialSource::anonymous()),
        TransportOptions {
            header_timeout: Duration::from_millis(300),
            ..options()
        },
    )
    .unwrap();
    let started = Instant::now();
    let error = transport.send(get("/version")).await.err();
    assert_eq!(
        error,
        Some(TransportError::Timeout {
            server: server.url()
        })
    );
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn proxy_url_tunnels_through_connect_with_basic_auth() {
    let server = ok_server();
    let proxy = ConnectProxy::start(false);
    let mut target = target(&server.url());
    target.proxy_url = Some(ProxyUrl::new(format!(
        "http://user:witness-pass@127.0.0.1:{}",
        proxy.port
    )));
    let transport = transport(target, Credentials::bearer("t"));
    assert_eq!(transport.send(get("/version")).await.unwrap().status(), 200);
    let connects = proxy.connects();
    assert_eq!(connects.len(), 1);
    assert_eq!(connects[0].target, format!("127.0.0.1:{}", server.port));
    assert_eq!(
        connects[0].proxy_authorization.as_deref(),
        Some("Basic dXNlcjp3aXRuZXNzLXBhc3M=")
    );
    assert_eq!(server.requests().len(), 1);
    assert!(!format!("{transport:?}").contains("witness"));
}

/// The `api.k8s.test` server (certificate for that name), reached through the proxy.
fn named_server() -> TlsServer {
    TlsServer::start(
        ServerSetup {
            certificate: "named-server.pem",
            key: "named-server-key.pem",
            client_ca: None,
        },
        |_| Reply::json(200, "{}"),
    )
}

fn proxied_transport(server: &str, proxy_env: ProxyEnv) -> HyperTransport {
    HyperTransport::new(
        target(server),
        Arc::new(StaticCredentialSource::anonymous()),
        TransportOptions {
            proxy_env,
            ..options()
        },
    )
    .unwrap()
}

fn https_proxy(proxy: &ConnectProxy, no_proxy: Option<&str>) -> ProxyEnv {
    ProxyEnv {
        https_proxy: Some(ProxyUrl::new(format!(
            "http://user:witness-pass@127.0.0.1:{}",
            proxy.port
        ))),
        http_proxy: None,
        no_proxy: no_proxy.map(String::from),
    }
}

#[tokio::test]
async fn environment_proxy_failures_hide_the_url() {
    let server = named_server();
    let proxy = ConnectProxy::start(true);
    // The proxy refuses the tunnel (407).
    let transport = proxied_transport(
        &format!("https://{PROXIED_HOST}:{}", server.port),
        https_proxy(&proxy, None),
    );
    let error = transport.send(get("/version")).await.err().unwrap();
    assert!(matches!(error, TransportError::Proxy { .. }), "{error:?}");
    assert_eq!(error.code(), Code::WatchProxyFailed);
    assert!(!error.to_string().contains("witness"), "{error}");
    assert!(
        !format!("{error:?}").contains(&proxy.port.to_string()),
        "{error:?}"
    );
    let connects = proxy.connects();
    assert_eq!(connects.len(), 1);
    assert_eq!(
        connects[0].target,
        format!("{PROXIED_HOST}:{}", server.port)
    );
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn environment_proxies_tunnel_unless_no_proxy_matches_the_port() {
    let server = named_server();
    let proxy = ConnectProxy::start(false);
    // NO_PROXY lists the host for another port only: the proxy is still used.
    let transport = proxied_transport(
        &format!("https://{PROXIED_HOST}:{}", server.port),
        https_proxy(&proxy, Some(&format!("{PROXIED_HOST}:1,127.0.0.1"))),
    );
    assert_eq!(transport.send(get("/version")).await.unwrap().status(), 200);
    let connects = proxy.connects();
    assert_eq!(connects.len(), 1);
    assert_eq!(
        connects[0].target,
        format!("{PROXIED_HOST}:{}", server.port)
    );
    assert_eq!(
        connects[0].proxy_authorization.as_deref(),
        Some("Basic dXNlcjp3aXRuZXNzLXBhc3M=")
    );
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn loopback_servers_skip_environment_proxies() {
    // Like kubectl: a kind, minikube or k3d server on 127.0.0.1 is reached directly
    // even when NO_PROXY does not list it.
    let server = ok_server();
    let proxy = ConnectProxy::start(true);
    let transport = proxied_transport(&server.url(), https_proxy(&proxy, None));
    assert_eq!(transport.send(get("/version")).await.unwrap().status(), 200);
    assert!(proxy.connects().is_empty());
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn construction_refuses_unusable_settings() {
    let source = || Arc::new(StaticCredentialSource::anonymous());
    let mut bad_ca = ClusterTarget::new("https://k8s.test:6443");
    bad_ca.trust = TrustAnchors::Bundle(CaBundle::from_pem("not a certificate"));
    assert!(matches!(
        HyperTransport::new(bad_ca, source(), TransportOptions::default()),
        Err(TransportError::Tls { .. })
    ));

    let mut https_proxy = target("https://k8s.test:6443");
    https_proxy.proxy_url = Some(ProxyUrl::new("https://user:witness-pass@proxy.test"));
    let error = HyperTransport::new(https_proxy, source(), TransportOptions::default()).err();
    assert!(
        matches!(&error, Some(TransportError::Proxy { server, .. }) if server == "https://k8s.test:6443"),
        "{error:?}"
    );

    let bad_agent = TransportOptions {
        user_agent: String::from("line\nbreak"),
        ..TransportOptions::default()
    };
    assert!(matches!(
        HyperTransport::new(target("https://k8s.test:6443"), source(), bad_agent),
        Err(TransportError::InvalidRequest { .. })
    ));
}

/// A GET that asks for the connection itself, as the shell of a container does.
fn upgrade(path: &str) -> ApiRequest {
    http::Request::get(path)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .body(Vec::new())
        .unwrap()
}

/// The shell of a container: after the `101`, the connection carries bytes both ways. It is
/// one of its own, in HTTP/1.1, with the trust and the token of the others, and it outlives
/// the transport's request.
#[tokio::test]
async fn an_upgraded_connection_carries_bytes_both_ways() {
    let server = TlsServer::start(ServerSetup::default(), |request| {
        if request.header("upgrade").is_none() {
            return Reply::json(200, "{}");
        }
        Reply::json(101, "")
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .body(ReplyBody::Echo)
    });
    let transport = transport(target(&server.url()), Credentials::bearer("witness-token"));
    // A connection waits in the pool: the upgrade does not take it.
    get_and_read(&transport, "/version").await;

    let response = transport.send(upgrade("/api/v1/exec")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    let upgraded = response.extensions().get::<UpgradedIo>().unwrap().clone();
    drop(response);
    let mut connection = upgraded.take().unwrap();
    assert!(upgraded.take().is_none(), "whoever asks first has it");

    for line in ["ls\r", "exit\r"] {
        connection.write_all(line.as_bytes()).await.unwrap();
        connection.flush().await.unwrap();
        let mut back = vec![0_u8; line.len()];
        connection.read_exact(&mut back).await.unwrap();
        assert_eq!(back, line.as_bytes());
    }
    drop(connection);

    let hellos = server.hellos();
    assert_eq!(hellos.len(), 2, "one connection each");
    // HTTP/2 has no upgrade: a server that speaks both must not choose it.
    assert!(!hellos[1].alpn.iter().any(|name| name == "h2"));
    let seen = server.requests();
    assert_eq!(
        seen[1].header("authorization"),
        Some("Bearer witness-token")
    );
}

/// A refusal is an answer like any other: its status and its body, no connection.
#[tokio::test]
async fn a_refused_upgrade_is_a_plain_answer() {
    let server = TlsServer::start(ServerSetup::default(), |_| {
        Reply::json(403, r#"{"kind":"Status","reason":"Forbidden"}"#)
    });
    let transport = transport(target(&server.url()), Credentials::bearer("t"));
    let response = transport.send(upgrade("/api/v1/exec")).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(response.extensions().get::<UpgradedIo>().is_none());
    let body = response.into_body().collect_limited(1 << 10).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("Forbidden"));
}
