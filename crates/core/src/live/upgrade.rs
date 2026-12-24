//! A connection to the API server that stopped being HTTP: after a `101 Switching
//! Protocols`, both sides write bytes when they want.
//!
//! The transport puts it in the extensions of the response; so does a fake server, over a
//! pipe in memory (`tokio::io::duplex`), so that a test needs no socket.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use http::header;
use tokio::io::{AsyncRead, AsyncWrite};

use super::api::ApiRequest;

/// Bytes both ways.
pub trait AsyncIo: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> AsyncIo for T {}

/// The connection behind a `101` response. The extensions of a response must be cloneable,
/// a connection is not: whoever asks first has it.
#[derive(Clone)]
pub struct UpgradedIo(Arc<Mutex<Option<Box<dyn AsyncIo>>>>);

impl UpgradedIo {
    /// Holds `connection` until someone takes it.
    pub fn new(connection: impl AsyncIo + 'static) -> UpgradedIo {
        UpgradedIo(Arc::new(Mutex::new(Some(Box::new(connection)))))
    }

    /// The connection, once.
    pub fn take(&self) -> Option<Box<dyn AsyncIo>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl fmt::Debug for UpgradedIo {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("UpgradedIo")
    }
}

/// Whether `request` asks for the connection itself (an `Upgrade` header).
pub fn is_upgrade(request: &ApiRequest) -> bool {
    request.headers().contains_key(header::UPGRADE)
}
