//! Local servers for the transport tests: an HTTPS server and an HTTP CONNECT proxy,
//! both on `127.0.0.1` only, running on plain threads with blocking I/O.
//!
//! The certificates come from `tests/fixtures/transport/` (see `generate.sh` there):
//! test-only keys, never used anywhere else.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert, WebPkiClientVerifier};
use rustls::sign::CertifiedKey;
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};

/// The content of a fixture file.
pub fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/transport")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The content of a fixture file, as text.
pub fn fixture_text(name: &str) -> String {
    String::from_utf8(fixture(name)).unwrap()
}

/// The DER of the first certificate of a PEM fixture.
pub fn certificate_der(name: &str) -> Vec<u8> {
    CertificateDer::pem_slice_iter(&fixture(name))
        .next()
        .unwrap()
        .unwrap()
        .to_vec()
}

/// One request as the HTTPS server saw it.
#[derive(Debug, Clone)]
pub struct SeenRequest {
    pub method: String,
    /// Path and query.
    pub target: String,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// DER of the client certificate, if the client sent one.
    pub client_certificate: Option<Vec<u8>>,
}

impl SeenRequest {
    /// The first value of a header.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What the client said in its TLS ClientHello.
#[derive(Debug, Clone, Default)]
pub struct SeenHello {
    pub server_name: Option<String>,
    pub alpn: Vec<String>,
}

/// The body of a reply.
#[derive(Debug, Clone)]
pub enum ReplyBody {
    /// A body with `Content-Length`.
    Fixed(Vec<u8>),
    /// A chunked body: each chunk after its delay.
    Chunked(Vec<(Duration, Vec<u8>)>),
    /// Announces `declared` bytes, sends `sent`, then closes the connection.
    Truncated { declared: usize, sent: Vec<u8> },
    /// Sends nothing at all and closes the connection (the request was read).
    HangUp,
    /// No body: after the headers (a `101`), sends back every byte it reads.
    Echo,
}

/// What the server answers.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: ReplyBody,
    /// Wait before sending the headers.
    pub delay: Duration,
}

impl Reply {
    /// A JSON reply.
    pub fn json(status: u16, body: &str) -> Self {
        Reply {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: ReplyBody::Fixed(body.as_bytes().to_vec()),
            delay: Duration::ZERO,
        }
    }

    /// Adds a header.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// Waits before the headers.
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Replaces the body.
    pub fn body(mut self, body: ReplyBody) -> Self {
        self.body = body;
        self
    }
}

type Handler = dyn Fn(&SeenRequest) -> Reply + Send + Sync;

/// Options of a [`TlsServer`].
pub struct ServerSetup {
    /// Fixture names of the server certificate and key.
    pub certificate: &'static str,
    pub key: &'static str,
    /// Fixture name of the CA that client certificates must chain to; `None` accepts
    /// clients without certificate.
    pub client_ca: Option<&'static str>,
}

impl Default for ServerSetup {
    fn default() -> Self {
        ServerSetup {
            certificate: "server.pem",
            key: "server-key.pem",
            client_ca: None,
        }
    }
}

/// An HTTPS/1.1 server on `127.0.0.1` with an ephemeral port.
pub struct TlsServer {
    pub port: u16,
    requests: Arc<Mutex<Vec<SeenRequest>>>,
    hellos: Arc<Mutex<Vec<SeenHello>>>,
}

impl TlsServer {
    /// Starts a server that answers each request with `handler`.
    pub fn start(
        setup: ServerSetup,
        handler: impl Fn(&SeenRequest) -> Reply + Send + Sync + 'static,
    ) -> Self {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let hellos = Arc::new(Mutex::new(Vec::new()));
        let config = Arc::new(server_config(&provider, &setup, Arc::clone(&hellos)));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<Handler> = Arc::new(handler);
        {
            let requests = Arc::clone(&requests);
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let config = Arc::clone(&config);
                    let requests = Arc::clone(&requests);
                    let handler = Arc::clone(&handler);
                    thread::spawn(move || serve_connection(stream, config, requests, handler));
                }
            });
        }
        TlsServer {
            port,
            requests,
            hellos,
        }
    }

    /// `https://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("https://127.0.0.1:{}", self.port)
    }

    /// The requests seen so far.
    pub fn requests(&self) -> Vec<SeenRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// The TLS ClientHellos seen so far.
    pub fn hellos(&self) -> Vec<SeenHello> {
        self.hellos.lock().unwrap().clone()
    }
}

fn server_config(
    provider: &Arc<CryptoProvider>,
    setup: &ServerSetup,
    hellos: Arc<Mutex<Vec<SeenHello>>>,
) -> ServerConfig {
    let chain: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(&fixture(setup.certificate))
            .collect::<Result<_, _>>()
            .unwrap();
    let key = PrivateKeyDer::from_pem_slice(&fixture(setup.key)).unwrap();
    let signing_key = provider.key_provider.load_private_key(key).unwrap();
    let resolver = RecordingResolver {
        key: Arc::new(CertifiedKey::new(chain, signing_key)),
        hellos,
    };
    let builder = ServerConfig::builder_with_provider(Arc::clone(provider))
        .with_safe_default_protocol_versions()
        .unwrap();
    let builder = match setup.client_ca {
        None => builder.with_no_client_auth(),
        Some(ca) => {
            let mut roots = RootCertStore::empty();
            for certificate in CertificateDer::pem_slice_iter(&fixture(ca)) {
                roots.add(certificate.unwrap()).unwrap();
            }
            let verifier =
                WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(provider))
                    .build()
                    .unwrap();
            builder.with_client_cert_verifier(verifier)
        }
    };
    let mut config = builder.with_cert_resolver(Arc::new(resolver));
    // This server speaks HTTP/1.1 only; the client offers h2 too.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}

/// Serves one certificate and records each ClientHello.
#[derive(Debug)]
struct RecordingResolver {
    key: Arc<CertifiedKey>,
    hellos: Arc<Mutex<Vec<SeenHello>>>,
}

impl ResolvesServerCert for RecordingResolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let seen = SeenHello {
            server_name: hello.server_name().map(str::to_string),
            alpn: hello
                .alpn()
                .map(|protocols| {
                    protocols
                        .map(|protocol| String::from_utf8_lossy(protocol).into_owned())
                        .collect()
                })
                .unwrap_or_default(),
        };
        self.hellos.lock().unwrap().push(seen);
        Some(Arc::clone(&self.key))
    }
}

fn serve_connection(
    stream: TcpStream,
    config: Arc<ServerConfig>,
    requests: Arc<Mutex<Vec<SeenRequest>>>,
    handler: Arc<Handler>,
) {
    let Ok(connection) = ServerConnection::new(config) else {
        return;
    };
    let mut tls = StreamOwned::new(connection, stream);
    loop {
        let Some(mut request) = read_request(&mut tls) else {
            return;
        };
        request.client_certificate = tls
            .conn
            .peer_certificates()
            .and_then(|chain| chain.first())
            .map(|certificate| certificate.to_vec());
        requests.lock().unwrap().push(request.clone());
        let reply = handler(&request);
        if matches!(reply.body, ReplyBody::Echo) {
            let _ = echo(&mut tls, &reply);
            return;
        }
        if write_reply(&mut tls, reply).is_err() {
            return;
        }
    }
}

/// Reads one request (headers and a `Content-Length` body); `None` at the end.
fn read_request(stream: &mut impl Read) -> Option<SeenRequest> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return None,
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_string();
    let target = request_line.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_lowercase(), value.trim().to_string()))
        .collect();
    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0_u8; length];
    stream.read_exact(&mut body).ok()?;
    Some(SeenRequest {
        method,
        target,
        headers,
        body,
        client_certificate: None,
    })
}

/// The headers of `reply`, then every byte of the client back to it, until it closes.
fn echo(stream: &mut (impl Read + Write), reply: &Reply) -> std::io::Result<()> {
    stream.write_all(head(reply).as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.flush()?;
    let mut buffer = [0_u8; 1024];
    loop {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        stream.write_all(&buffer[..read])?;
        stream.flush()?;
    }
}

/// The status line and the headers of `reply`, without the empty line.
fn head(reply: &Reply) -> String {
    let mut head = format!("HTTP/1.1 {} Test\r\n", reply.status);
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head
}

fn write_reply(stream: &mut impl Write, reply: Reply) -> std::io::Result<()> {
    thread::sleep(reply.delay);
    let mut head = head(&reply);
    match reply.body {
        ReplyBody::Fixed(body) => {
            head.push_str(&format!("content-length: {}\r\n\r\n", body.len()));
            stream.write_all(head.as_bytes())?;
            stream.write_all(&body)?;
            stream.flush()
        }
        ReplyBody::Chunked(chunks) => {
            head.push_str("transfer-encoding: chunked\r\n\r\n");
            stream.write_all(head.as_bytes())?;
            stream.flush()?;
            for (delay, chunk) in chunks {
                thread::sleep(delay);
                stream.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())?;
                stream.write_all(&chunk)?;
                stream.write_all(b"\r\n")?;
                stream.flush()?;
            }
            stream.write_all(b"0\r\n\r\n")?;
            stream.flush()
        }
        ReplyBody::Truncated { declared, sent } => {
            head.push_str(&format!("content-length: {declared}\r\n\r\n"));
            stream.write_all(head.as_bytes())?;
            stream.write_all(&sent)?;
            stream.flush()?;
            // Ends the connection: the reader sees the body interrupted.
            Err(std::io::Error::other("truncated on purpose"))
        }
        // Ends the connection before any answer.
        ReplyBody::HangUp => Err(std::io::Error::other("hung up on purpose")),
        // `serve_connection` does not come here for it.
        ReplyBody::Echo => Err(std::io::Error::other("the connection is not HTTP any more")),
    }
}

/// What the proxy saw of one CONNECT.
#[derive(Debug, Clone)]
pub struct SeenConnect {
    /// `host:port` of the CONNECT line.
    pub target: String,
    pub proxy_authorization: Option<String>,
}

/// The name the test proxy resolves to `127.0.0.1` (the SAN of `named-server.pem`):
/// environment proxies are not used for loopback servers, so proxied tests use it.
pub const PROXIED_HOST: &str = "api.k8s.test";

/// An HTTP CONNECT proxy on `127.0.0.1` that only tunnels to `127.0.0.1` (or to
/// [`PROXIED_HOST`], which it resolves to `127.0.0.1` itself: no DNS lookup).
pub struct ConnectProxy {
    pub port: u16,
    connects: Arc<Mutex<Vec<SeenConnect>>>,
}

impl ConnectProxy {
    /// Starts the proxy; with `refuse`, every CONNECT gets a 407.
    pub fn start(refuse: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let connects = Arc::new(Mutex::new(Vec::new()));
        {
            let connects = Arc::clone(&connects);
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let connects = Arc::clone(&connects);
                    thread::spawn(move || tunnel(stream, refuse, connects));
                }
            });
        }
        ConnectProxy { port, connects }
    }

    /// The CONNECT requests seen so far.
    pub fn connects(&self) -> Vec<SeenConnect> {
        self.connects.lock().unwrap().clone()
    }
}

fn tunnel(client: TcpStream, refuse: bool, connects: Arc<Mutex<Vec<SeenConnect>>>) {
    let mut reader = BufReader::new(client.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut proxy_authorization = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("proxy-authorization")
        {
            proxy_authorization = Some(value.trim().to_string());
        }
    }
    let target = request_line
        .split(' ')
        .nth(1)
        .unwrap_or_default()
        .to_string();
    connects.lock().unwrap().push(SeenConnect {
        target: target.clone(),
        proxy_authorization,
    });
    let mut client = client;
    let local = match target.split_once(':') {
        Some(("127.0.0.1", port)) => format!("127.0.0.1:{port}"),
        Some((host, port)) if host == PROXIED_HOST => format!("127.0.0.1:{port}"),
        _ => String::new(),
    };
    if refuse || local.is_empty() {
        let _ = client
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\ncontent-length: 0\r\n\r\n");
        return;
    }
    let Ok(server) = TcpStream::connect(&local) else {
        let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\ncontent-length: 0\r\n\r\n");
        return;
    };
    if client
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .is_err()
    {
        return;
    }
    let (mut client_read, mut server_write) = (reader, server.try_clone().unwrap());
    let (mut server_read, mut client_write) = (server, client);
    thread::spawn(move || {
        let _ = std::io::copy(&mut client_read, &mut server_write);
        let _ = server_write.shutdown(Shutdown::Write);
    });
    let _ = std::io::copy(&mut server_read, &mut client_write);
    let _ = client_write.shutdown(Shutdown::Write);
}

/// A port on `127.0.0.1` where nothing listens.
pub fn closed_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// A listener that accepts connections and never answers (a half-open server).
pub fn silent_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    port
}
