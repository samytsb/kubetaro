//! The stream of a shell the app opens in a container by itself, without `kubectl`: one
//! request, then bytes both ways until the program ends.
//!
//! # The request
//!
//! `GET /api/v1/namespaces/<ns>/pods/<pod>/exec?container=<c>&command=<sh>&stdin=true`
//! `&stdout=true&tty=true`, with the headers of a WebSocket, over a connection of its own
//! (see [`crate::live::UpgradedIo`]). `stderr` is not asked for: a program with a terminal
//! has one output. The API server checks `get` on `pods/exec` (a WebSocket is a `GET`) and,
//! since Kubernetes 1.35, `create` too, as for `kubectl exec`.
//!
//! # The protocol
//!
//! `v5.channel.k8s.io`, or `v4.channel.k8s.io` before Kubernetes 1.29: each binary message
//! starts with the number of its channel ([`protocol`]). The frames are read and written by
//! `tungstenite` over buffers in memory ([`socket`]), so everything here is tested without
//! a socket.
//!
//! # How it ends
//!
//! The server says how the program ended on the error channel: [`ShellEnd`] keeps what a
//! person needs to know. When it says nothing, the connection was cut. A ping leaves every
//! [`PING_INTERVAL`]; without a byte from the server for [`SILENCE_LIMIT`], the connection
//! is lost too: a laptop that slept, a VPN that changed.
//!
//! # What never happens
//!
//! No byte of the session goes to a log, a file or an error text. The one text kept from
//! the cluster is the reason of a refusal, cleaned for display. `tungstenite` writes the
//! frames it sees to the `log` crate, at its lowest level: the app installs no logger for
//! that crate, and `crates/shell/tests/never_logged.rs` runs a shell to check it.

pub mod command;
#[cfg(any(test, feature = "testkit"))]
pub mod fake;
pub mod lifeline;
pub mod protocol;
mod socket;

use std::time::Duration;

use bytes::{Buf, BytesMut};
use http::{HeaderValue, StatusCode, header};
use kd_api::pod_shell::{ShellEnd, TerminalSize};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior};
use tungstenite::handshake::client::generate_key;
use tungstenite::handshake::derive_accept_key;

use self::protocol::{FromServer, Status};
use self::socket::{Received, Socket};
use crate::delete::status_message;
use crate::live::{ApiRequest, ApiTransport, AsyncIo, TransportError, UpgradedIo};

/// Time between two pings.
pub const PING_INTERVAL: Duration = Duration::from_secs(15);

/// How long the server may stay silent, pongs included, before the connection is lost.
pub const SILENCE_LIMIT: Duration = Duration::from_secs(50);

/// How long the whole opening may take, credentials and proxy included.
const OPEN_DEADLINE: Duration = Duration::from_secs(45);

/// How long a last message may take to leave when the user closes the shell.
const CLOSE_DEADLINE: Duration = Duration::from_secs(2);

/// The most bytes read at once.
const READ_BYTES: usize = 32 * 1024;

/// The most bytes of the keys in one message: a paste goes in several.
const MAX_STDIN_BYTES: usize = 16 * 1024;

/// While more than this waits to leave, what the user types waits its turn.
const MAX_WAITING_BYTES: usize = 256 * 1024;

/// Largest refusal read.
const MAX_REFUSAL_BYTES: usize = 64 * 1024;

/// Where to open a program, and which one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecRequest {
    /// The namespace.
    pub namespace: String,
    /// The Pod.
    pub pod: String,
    /// The container.
    pub container: String,
    /// The program (`sh`, `bash`), looked up in the image.
    pub program: String,
}

impl ExecRequest {
    /// The path and the query of the request.
    fn path(&self) -> String {
        format!(
            "/api/v1/namespaces/{}/pods/{}/exec?container={}&command={}\
             &stdin=true&stdout=true&tty=true",
            encode(&self.namespace),
            encode(&self.pod),
            encode(&self.container),
            encode(&self.program),
        )
    }
}

/// The request for `path`, with the headers of a WebSocket.
fn upgrade(path: &str, key: &str) -> Option<ApiRequest> {
    let mut request = http::Request::get(path).body(Vec::new()).ok()?;
    let headers = request.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(
        header::SEC_WEBSOCKET_VERSION,
        HeaderValue::from_static("13"),
    );
    headers.insert(header::SEC_WEBSOCKET_KEY, HeaderValue::from_str(key).ok()?);
    headers.insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_static(protocol::SUBPROTOCOLS),
    );
    Some(request)
}

/// What the user does in the shell.
#[derive(Clone, PartialEq, Eq)]
pub enum Input {
    /// Bytes for the program: keys, a paste, an answer of the terminal.
    Bytes(Vec<u8>),
    /// The terminal has another size.
    Resize(TerminalSize),
}

impl std::fmt::Debug for Input {
    /// Never what was typed.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Input::Bytes(bytes) => write!(formatter, "Bytes({})", bytes.len()),
            Input::Resize(size) => write!(formatter, "Resize({}x{})", size.cols, size.rows),
        }
    }
}

/// A program that runs in a container, attached to the app.
pub struct ExecStream {
    connection: Box<dyn AsyncIo>,
    socket: Socket,
}

impl ExecStream {
    /// Opens `request` through `transport`, or says why it cannot be.
    pub async fn open(
        transport: &dyn ApiTransport,
        request: &ExecRequest,
    ) -> Result<ExecStream, ShellEnd> {
        ExecStream::open_path(transport, &request.path()).await
    }

    /// Opens the exec whose path and query are `path`.
    async fn open_path(transport: &dyn ApiTransport, path: &str) -> Result<ExecStream, ShellEnd> {
        match tokio::time::timeout(OPEN_DEADLINE, connect(transport, path)).await {
            Ok(opened) => opened,
            Err(_elapsed) => Err(ShellEnd::Unreachable),
        }
    }

    /// Carries the session: `size` first, then what comes from `input` to the program, and
    /// what the program writes to `output`, until one of them ends. `input` closed means
    /// that the user closed the shell: `None`.
    ///
    /// Reading never waits for writing: a program that echoes a large paste would otherwise
    /// wait for the app, which would wait for it.
    pub async fn run(
        self,
        size: TerminalSize,
        input: &mut mpsc::UnboundedReceiver<Input>,
        output: impl FnMut(&[u8]),
    ) -> Option<ShellEnd> {
        self.carry(Some(size), input, output).await
    }

    /// The same; no size is sent to a program without a terminal ([`lifeline`]).
    async fn carry(
        self,
        size: Option<TerminalSize>,
        input: &mut mpsc::UnboundedReceiver<Input>,
        mut output: impl FnMut(&[u8]),
    ) -> Option<ShellEnd> {
        let (mut reader, mut writer) = tokio::io::split(self.connection);
        let mut socket = self.socket;
        if let Some(size) = size {
            socket.send(protocol::resize(size));
        }
        let mut waiting = BytesMut::from(&socket.take_outgoing()[..]);
        let mut flushed = false;
        // A connection that takes nothing more may still hold the last word of the server.
        let mut writes = true;
        let mut status: Option<Status> = None;
        let mut typed = false;
        let mut heard = Instant::now();
        let mut pings = tokio::time::interval_at(heard + PING_INTERVAL, PING_INTERVAL);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut buffer = vec![0; READ_BYTES];
        loop {
            tokio::select! {
                read = reader.read(&mut buffer) => match read {
                    Ok(0) | Err(_) => return Some(ended(status, typed)),
                    Ok(length) => {
                        heard = Instant::now();
                        socket.received(&buffer[..length]);
                        if !read_messages(&mut socket, &mut status, &mut output) {
                            return Some(ended(status, typed));
                        }
                        // A program that writes without end must not keep the thread.
                        tokio::task::yield_now().await;
                    }
                },
                written = write_some(&mut writer, &waiting), if writes && !flushed => {
                    match written {
                        // Nothing was left: all of it is on its way.
                        Ok(0) => flushed = true,
                        Ok(length) => waiting.advance(length),
                        Err(_) => writes = false,
                    }
                }
                sent = input.recv(), if waiting.len() < MAX_WAITING_BYTES => match sent {
                    Some(Input::Bytes(bytes)) => {
                        typed = true;
                        for part in bytes.chunks(MAX_STDIN_BYTES) {
                            socket.send(protocol::stdin(part));
                        }
                    }
                    Some(Input::Resize(size)) => socket.send(protocol::resize(size)),
                    None => {
                        socket.close();
                        waiting.extend_from_slice(&socket.take_outgoing());
                        // The server ends the program: it gets the hang-up of a terminal.
                        let goodbye = async {
                            let _ = writer.write_all(&waiting).await;
                            let _ = writer.shutdown().await;
                        };
                        let _ = tokio::time::timeout(CLOSE_DEADLINE, goodbye).await;
                        return None;
                    }
                },
                _ = pings.tick() => {
                    if heard.elapsed() >= SILENCE_LIMIT {
                        return Some(ended(status, typed));
                    }
                    socket.ping();
                }
            }
            let more = socket.take_outgoing();
            if writes && !more.is_empty() {
                waiting.extend_from_slice(&more);
                flushed = false;
            }
        }
    }
}

/// Writes some of `waiting` and says how much; flushes and says 0 when nothing waits.
async fn write_some(
    writer: &mut (impl AsyncWrite + Unpin),
    waiting: &[u8],
) -> std::io::Result<usize> {
    if waiting.is_empty() {
        writer.flush().await?;
        return Ok(0);
    }
    match writer.write(waiting).await? {
        0 => Err(std::io::ErrorKind::WriteZero.into()),
        length => Ok(length),
    }
}

/// Reads the messages that arrived; returns whether the session goes on.
fn read_messages(
    socket: &mut Socket,
    status: &mut Option<Status>,
    output: &mut impl FnMut(&[u8]),
) -> bool {
    loop {
        match socket.next() {
            Received::Message(message) => match protocol::read(&message) {
                Some(FromServer::Output(bytes)) => output(bytes),
                // Its last word: the program ended.
                Some(FromServer::Ended(said)) => {
                    *status = Some(said);
                    return false;
                }
                None => {}
            },
            Received::Nothing => return true,
            Received::Closed => return false,
        }
    }
}

impl std::fmt::Debug for ExecStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ExecStream")
    }
}

/// How a session ended, from the last word of the server: without one, the connection was
/// cut.
fn ended(status: Option<Status>, typed: bool) -> ShellEnd {
    status.map_or(ShellEnd::ConnectionLost, |status| status.into_end(typed))
}

/// The handshake.
async fn connect(transport: &dyn ApiTransport, path: &str) -> Result<ExecStream, ShellEnd> {
    let refused = |message: &str| ShellEnd::Refused {
        message: message.to_string(),
    };
    let key = generate_key();
    let sent = upgrade(path, &key).ok_or_else(|| refused(""))?;
    let response = transport.send(sent).await.map_err(|error| match error {
        TransportError::Credentials(_) | TransportError::InvalidRequest { .. } => {
            ShellEnd::Refused {
                message: error.to_string(),
            }
        }
        _ => ShellEnd::Unreachable,
    })?;
    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        let status = response.status();
        let body = response
            .into_body()
            .collect_limited(MAX_REFUSAL_BYTES)
            .await
            .unwrap_or_default();
        let said = status_message(&body);
        if said.is_none() && protocol::kubelet_says_not_running(status, &body) {
            return Err(ShellEnd::NotRunning);
        }
        return Err(protocol::refusal(status, said));
    }
    let headers = response.headers();
    let accepted = headers
        .get(header::SEC_WEBSOCKET_ACCEPT)
        .is_some_and(|accept| accept.as_bytes() == derive_accept_key(key.as_bytes()).as_bytes());
    let spoken = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|name| name.to_str().ok())
        .is_some_and(protocol::speaks);
    let connection = response
        .extensions()
        .get::<UpgradedIo>()
        .and_then(UpgradedIo::take);
    match connection {
        Some(connection) if accepted && spoken => Ok(ExecStream {
            connection,
            socket: Socket::client(),
        }),
        // A proxy that answers for the API server, without knowing what was asked.
        _ => Err(refused("")),
    }
}

/// Percent-encodes a value of the path or of the query.
fn encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests;
