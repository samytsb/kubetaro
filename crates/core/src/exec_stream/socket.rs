//! The frames of the WebSocket, over buffers in memory: `tungstenite` reads and writes as if
//! it held a connection, and the session carries the bytes ([`super::ExecStream`]).

use std::io::{self, Read, Write};

use bytes::{Buf, Bytes, BytesMut};
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Error, Message, WebSocket};

/// The largest message read: the API server sends 32 KB at most.
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

/// The two directions of a connection.
#[derive(Default)]
struct Pipe {
    incoming: BytesMut,
    outgoing: Vec<u8>,
}

impl Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.incoming.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let length = buffer.len().min(self.incoming.len());
        buffer[..length].copy_from_slice(&self.incoming[..length]);
        self.incoming.advance(length);
        Ok(length)
    }
}

impl Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.outgoing.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What came from the other side.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Received {
    /// A message.
    Message(Bytes),
    /// Nothing whole yet.
    Nothing,
    /// The other side closed the WebSocket, or spoke something else.
    Closed,
}

/// One side of a WebSocket.
pub(super) struct Socket(WebSocket<Pipe>);

impl Socket {
    /// The side of the app, once the handshake is done.
    pub(super) fn client() -> Socket {
        Socket::new(Role::Client)
    }

    /// The side of the API server (tests).
    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn server() -> Socket {
        Socket::new(Role::Server)
    }

    fn new(role: Role) -> Socket {
        let config = WebSocketConfig::default()
            .read_buffer_size(32 * 1024)
            .write_buffer_size(0)
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        Socket(WebSocket::from_raw_socket(
            Pipe::default(),
            role,
            Some(config),
        ))
    }

    /// Bytes came from the connection.
    pub(super) fn received(&mut self, bytes: &[u8]) {
        self.0.get_mut().incoming.extend_from_slice(bytes);
    }

    /// The next whole message.
    pub(super) fn next(&mut self) -> Received {
        loop {
            match self.0.read() {
                Ok(Message::Binary(bytes)) => return Received::Message(bytes),
                Ok(Message::Text(text)) => return Received::Message(text.into()),
                // A ping is answered by itself; the answer leaves with the next flush.
                Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => {}
                Ok(Message::Close(_)) => return Received::Closed,
                Err(Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {
                    return Received::Nothing;
                }
                Err(_) => return Received::Closed,
            }
        }
    }

    /// Sends a message. Once the other side closed, nothing is sent any more.
    pub(super) fn send(&mut self, message: Vec<u8>) {
        let _ = self.0.send(Message::binary(message));
    }

    /// Asks for a sign of life.
    pub(super) fn ping(&mut self) {
        let _ = self.0.send(Message::Ping(Bytes::new()));
    }

    /// Says goodbye.
    pub(super) fn close(&mut self) {
        let _ = self.0.close(None);
        let _ = self.0.flush();
    }

    /// The bytes to write on the connection.
    pub(super) fn take_outgoing(&mut self) -> Vec<u8> {
        let _ = self.0.flush();
        std::mem::take(&mut self.0.get_mut().outgoing)
    }
}
