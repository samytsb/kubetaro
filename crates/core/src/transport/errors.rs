//! Turning hyper, hyper-util and rustls errors into a [`TransportError`].
//!
//! The reasons are short English texts built from the kind of error, never from a
//! header, a body or a proxy URL; they are safe in logs.

use std::error::Error as StdError;
use std::io;

use thiserror::Error;

use crate::live::TransportError;

/// The connect timeout (TCP, proxy and TLS handshakes together) expired.
#[derive(Debug, Error)]
#[error("connect timed out")]
pub(crate) struct ConnectTimedOut;

/// The proxy could not be reached, or refused the tunnel. `reason` is the fixed text of
/// hyper-util's tunnel or SOCKS error, never the proxy URL.
#[derive(Debug, Error)]
#[error("{reason}")]
pub(crate) struct ProxyFailure {
    pub(crate) reason: String,
}

impl ProxyFailure {
    /// Keeps only the top-level text of `error` (its sources may name the proxy).
    pub(crate) fn from_error(error: &dyn StdError) -> Self {
        ProxyFailure {
            reason: error.to_string(),
        }
    }
}

/// The [`TransportError`] of a failed request to `server` (`scheme://host:port`).
///
/// hyper-util tells whether the failure came from the connect step (TCP, proxy, TLS):
/// nothing was sent then. A reset or a closed connection outside that step came once
/// the request could have been written, so it is [`TransportError::ConnectionLost`].
pub(crate) fn classify(error: &(dyn StdError + 'static), server: &str) -> TransportError {
    let after_connect =
        find::<hyper_util::client::legacy::Error>(error).is_some_and(|client| !client.is_connect());
    match classify_failure(error, server) {
        TransportError::Unreachable { server, reason } if after_connect => {
            TransportError::ConnectionLost { server, reason }
        }
        other => other,
    }
}

/// [`classify`], without telling whether the request could have been written.
fn classify_failure(error: &(dyn StdError + 'static), server: &str) -> TransportError {
    let server = server.to_string();
    if find::<ConnectTimedOut>(error).is_some() {
        return TransportError::Timeout { server };
    }
    if let Some(failure) = find::<ProxyFailure>(error) {
        return TransportError::Proxy {
            server,
            reason: failure.reason.clone(),
        };
    }
    if let Some(tls) = find::<rustls::Error>(error) {
        return TransportError::Tls {
            server,
            reason: tls_reason(tls),
        };
    }
    let reason = match io_kind(error) {
        Some(io::ErrorKind::TimedOut) => return TransportError::Timeout { server },
        Some(io::ErrorKind::ConnectionRefused) => "connection refused",
        Some(io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted) => {
            "connection reset"
        }
        Some(
            io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::AddrNotAvailable,
        ) => "no route to host",
        Some(io::ErrorKind::UnexpectedEof) => "connection closed",
        _ if any_node_says(error, "dns error") => "name resolution failed",
        _ if find::<hyper::Error>(error).is_some_and(hyper::Error::is_incomplete_message) => {
            "connection closed before the response"
        }
        _ => "connection failed",
    };
    TransportError::Unreachable {
        server,
        reason: reason.to_string(),
    }
}

/// A short reason for a rustls error.
fn tls_reason(error: &rustls::Error) -> String {
    use rustls::CertificateError;
    match error {
        rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer) => {
            String::from("the server certificate is not signed by a trusted authority")
        }
        rustls::Error::InvalidCertificate(
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
        ) => String::from("the server certificate does not match the server name"),
        rustls::Error::InvalidCertificate(
            CertificateError::Expired | CertificateError::ExpiredContext { .. },
        ) => String::from("the server certificate expired"),
        rustls::Error::AlertReceived(alert) => {
            format!(
                "the server ended the handshake ({alert:?}); is the client certificate accepted?"
            )
        }
        other => other.to_string(),
    }
}

/// The first error of type `T` in the chain of `error`, looking inside `io::Error`
/// wrappers too (their `source` skips the wrapped error).
fn find<'a, T: StdError + 'static>(error: &'a (dyn StdError + 'static)) -> Option<&'a T> {
    let mut current = Some(error);
    while let Some(node) = current {
        if let Some(found) = node.downcast_ref::<T>() {
            return Some(found);
        }
        current = next(node);
    }
    None
}

/// The next error of the chain: the wrapped error of an `io::Error`, else `source`.
fn next<'a>(node: &'a (dyn StdError + 'static)) -> Option<&'a (dyn StdError + 'static)> {
    if let Some(io_error) = node.downcast_ref::<io::Error>()
        && let Some(inner) = io_error.get_ref()
    {
        return Some(inner);
    }
    node.source()
}

/// The first specific `io::ErrorKind` of the chain (not `Other`).
fn io_kind(error: &(dyn StdError + 'static)) -> Option<io::ErrorKind> {
    let mut current = Some(error);
    while let Some(node) = current {
        if let Some(io_error) = node.downcast_ref::<io::Error>()
            && io_error.kind() != io::ErrorKind::Other
        {
            return Some(io_error.kind());
        }
        current = next(node);
    }
    None
}

/// Whether one error of the chain displays exactly `text` (hyper-util's connect error
/// is not public; its texts are fixed, such as `dns error`).
fn any_node_says(error: &(dyn StdError + 'static), text: &str) -> bool {
    let mut current = Some(error);
    while let Some(node) = current {
        if node.to_string() == text {
            return true;
        }
        current = next(node);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_errors_are_found_inside_io_errors() {
        let tls = io::Error::other(io::Error::new(
            io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer),
        ));
        let error = classify(&tls, "https://k8s.test:6443");
        assert!(
            matches!(&error, TransportError::Tls { reason, .. } if reason.contains("trusted")),
            "{error:?}"
        );

        let refused = io::Error::other(io::Error::from(io::ErrorKind::ConnectionRefused));
        assert_eq!(
            classify(&refused, "https://k8s.test:6443"),
            TransportError::Unreachable {
                server: String::from("https://k8s.test:6443"),
                reason: String::from("connection refused"),
            }
        );

        let timeout = io::Error::other(ConnectTimedOut);
        assert_eq!(
            classify(&timeout, "https://k8s.test:6443"),
            TransportError::Timeout {
                server: String::from("https://k8s.test:6443"),
            }
        );

        let proxy = ProxyFailure {
            reason: String::from("tunnel error: unsuccessful"),
        };
        assert!(matches!(
            classify(&proxy, "https://k8s.test:6443"),
            TransportError::Proxy { .. }
        ));
    }
}
