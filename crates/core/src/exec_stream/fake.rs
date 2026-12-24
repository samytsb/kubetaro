//! The other end of a shell, for tests: a container in memory, over a pipe. No socket, no
//! cluster, no program.
//!
//! [`crate::live::fake::FakeResponse::exec`] answers an exec with one: the handshake is
//! checked and answered as an API server does, then the script of the test plays the program.

use std::fmt;
use std::sync::Arc;

use http::{HeaderMap, HeaderValue, StatusCode, header};
use kd_api::pod_shell::TerminalSize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tungstenite::handshake::derive_accept_key;

use super::socket::{Received, Socket};
use crate::live::{ApiRequest, ApiResponse, AsyncIo, BodyStream, BoxFuture, UpgradedIo};

/// What a fake program does once the app is attached to it.
#[derive(Clone)]
pub struct FakeProgram(Arc<dyn Fn(FakeContainer) -> BoxFuture<'static, ()> + Send + Sync>);

impl FakeProgram {
    /// A program played by `script`.
    pub fn new<F, Fut>(script: F) -> FakeProgram
    where
        F: Fn(FakeContainer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        FakeProgram(Arc::new(move |container| Box::pin(script(container))))
    }

    /// A small shell: a prompt, an echo of what is typed, `exit` (or ⌃D) to leave, and
    /// `size` to say how big its terminal is.
    pub fn shell() -> FakeProgram {
        FakeProgram::new(|mut container: FakeContainer| async move {
            container.write(b"/ # ").await;
            let mut line = Vec::new();
            let mut size = TerminalSize::default();
            while let Some(said) = container.next().await {
                match said {
                    FromApp::Resize(new) => size = new,
                    FromApp::Bytes(bytes) => {
                        for byte in bytes {
                            match byte {
                                b'\r' => {
                                    let command = String::from_utf8_lossy(&line).into_owned();
                                    line.clear();
                                    match command.as_str() {
                                        "exit" => {
                                            container.write(b"\r\n").await;
                                            container.exit(0).await;
                                            return;
                                        }
                                        "size" => {
                                            let answer =
                                                format!("\r\n{}x{}\r\n/ # ", size.cols, size.rows);
                                            container.write(answer.as_bytes()).await;
                                        }
                                        "" => container.write(b"\r\n/ # ").await,
                                        other => {
                                            let answer =
                                                format!("\r\nsh: {other}: not found\r\n/ # ");
                                            container.write(answer.as_bytes()).await;
                                        }
                                    }
                                }
                                0x04 => {
                                    container.exit(0).await;
                                    return;
                                }
                                _ => {
                                    line.push(byte);
                                    container.write(&[byte]).await;
                                }
                            }
                        }
                    }
                }
            }
        })
    }

    /// The `101` response to `request`, with the program at the other end of its
    /// connection; a `400` when the request is not an exec the API server would accept.
    pub(crate) fn answer(&self, request: &ApiRequest) -> ApiResponse {
        let mut response = http::Response::new(BodyStream::new(futures_util::stream::empty()));
        let Some(headers) = handshake(request.headers()) else {
            *response.status_mut() = StatusCode::BAD_REQUEST;
            return response;
        };
        let (app, container) = tokio::io::duplex(64 * 1024);
        *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        *response.headers_mut() = headers;
        response.extensions_mut().insert(UpgradedIo::new(app));
        tokio::spawn((self.0)(FakeContainer::new(container)));
        response
    }
}

impl fmt::Debug for FakeProgram {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("FakeProgram")
    }
}

/// The headers of the `101`, when those of the request are the ones of a WebSocket that
/// speaks the newest version.
fn handshake(asked: &HeaderMap) -> Option<HeaderMap> {
    let value = |name| asked.get(name).and_then(|value| value.to_str().ok());
    let right = value(header::CONNECTION) == Some("Upgrade")
        && value(header::UPGRADE) == Some("websocket")
        && value(header::SEC_WEBSOCKET_VERSION) == Some("13");
    let key = value(header::SEC_WEBSOCKET_KEY).filter(|_| right)?;
    let version = value(header::SEC_WEBSOCKET_PROTOCOL)?.split(", ").next()?;
    let mut headers = HeaderMap::new();
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(
        header::SEC_WEBSOCKET_ACCEPT,
        HeaderValue::from_str(&derive_accept_key(key.as_bytes())).ok()?,
    );
    headers.insert(
        header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_str(version).ok()?,
    );
    Some(headers)
}

/// What the app sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FromApp {
    /// Keys, a paste, an answer of the terminal.
    Bytes(Vec<u8>),
    /// A new size.
    Resize(TerminalSize),
}

/// The container at the other end.
pub struct FakeContainer {
    connection: Box<dyn AsyncIo>,
    socket: Socket,
}

impl FakeContainer {
    /// The other end of `connection`, once the handshake is done.
    pub fn new(connection: impl AsyncIo + 'static) -> FakeContainer {
        FakeContainer {
            connection: Box::new(connection),
            socket: Socket::server(),
        }
    }

    /// What the app sends next; `None` once it closed the shell or its connection.
    pub async fn next(&mut self) -> Option<FromApp> {
        let mut buffer = vec![0; 4096];
        loop {
            match self.socket.next() {
                Received::Message(message) => match message.split_first() {
                    Some((0, bytes)) => return Some(FromApp::Bytes(bytes.to_vec())),
                    Some((4, size)) => {
                        let size: serde_json::Value = serde_json::from_slice(size).ok()?;
                        let cells = |name: &str| u16::try_from(size[name].as_u64()?).ok();
                        return Some(FromApp::Resize(TerminalSize {
                            cols: cells("Width")?,
                            rows: cells("Height")?,
                        }));
                    }
                    _ => {}
                },
                Received::Nothing => {
                    self.flush().await;
                    match self.connection.read(&mut buffer).await {
                        Ok(0) | Err(_) => return None,
                        Ok(length) => self.socket.received(&buffer[..length]),
                    }
                }
                Received::Closed => {
                    self.flush().await;
                    return None;
                }
            }
        }
    }

    /// The program writes `bytes`.
    pub async fn write(&mut self, bytes: &[u8]) {
        self.send(1, bytes).await;
    }

    /// The program ends with `code`.
    pub async fn exit(&mut self, code: i32) {
        let status = if code == 0 {
            serde_json::json!({"metadata": {}, "status": "Success"})
        } else {
            serde_json::json!({
                "metadata": {},
                "status": "Failure",
                "reason": "NonZeroExitCode",
                "message": format!("command terminated with non-zero exit code: {code}"),
                "details": {"causes": [{"reason": "ExitCode", "message": code.to_string()}]},
            })
        };
        self.end(&status.to_string()).await;
    }

    /// The server says how the program ended, with a `Status` in JSON.
    pub async fn end(&mut self, status: &str) {
        self.send(3, status.as_bytes()).await;
    }

    /// A message on a channel, any one.
    pub async fn send(&mut self, channel: u8, content: &[u8]) {
        let mut message = vec![channel];
        message.extend_from_slice(content);
        self.socket.send(message);
        self.flush().await;
    }

    async fn flush(&mut self) {
        let bytes = self.socket.take_outgoing();
        // The app may be gone: the test then sees what it did before.
        let _ = self.connection.write_all(&bytes).await;
    }
}
