//! Credentials without a plugin: an inline token, a token file, a client certificate and
//! key (inline or files). Files are read again on each refresh, so that rotated tokens
//! and certificates are picked up.

use std::path::Path;
use std::sync::Mutex;

use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::kubeconfig::files::read_capped;
use crate::live::{
    AuthError, AuthProgress, AuthSpec, BearerSource, BoxFuture, ClientIdentity, CredentialSource,
    Credentials, HasCode, PemSource, RefreshReason, UnsupportedAuth,
};

use super::lock;

/// Reads the static credentials of `auth` once (token, token file, certificate files),
/// without exec: the helper behind the non-exec sources.
///
/// The token of a file is trimmed (like client-go); an empty token, an unreadable file,
/// or a certificate or key that is not PEM gives [`AuthError::CredentialsUnreadable`].
/// The returned serial is 1 when there are credentials, 0 for anonymous access.
pub fn read_static_credentials(auth: &AuthSpec) -> Result<Credentials, AuthError> {
    if let Some(unsupported) = &auth.unsupported {
        return Err(unsupported_error(unsupported));
    }
    let bearer = match &auth.bearer {
        None => None,
        Some(BearerSource::Inline(token)) => Some(token.clone()),
        Some(BearerSource::File(path)) => Some(read_token_file(path)?),
    };
    let client_identity = match &auth.client_certificate {
        None => None,
        Some(source) => {
            let certificate_pem = read_pem(&source.certificate)?;
            let key_pem = read_pem(&source.key)?;
            check_identity(&certificate_pem, &key_pem).map_err(|()| {
                AuthError::CredentialsUnreadable {
                    path: pem_path(&source.certificate)
                        .or_else(|| pem_path(&source.key))
                        .map(Path::to_path_buf),
                }
            })?;
            Some(ClientIdentity {
                certificate_pem,
                key_pem,
            })
        }
    };
    let serial = u64::from(bearer.is_some() || client_identity.is_some());
    Ok(Credentials {
        bearer,
        client_identity,
        expires_at: None,
        serial,
    })
}

/// The error of an unsupported method.
pub(super) fn unsupported_error(unsupported: &UnsupportedAuth) -> AuthError {
    let name = match unsupported {
        UnsupportedAuth::AuthProvider { name } => name.clone(),
        UnsupportedAuth::BasicAuth => String::from("basic-auth"),
        UnsupportedAuth::Impersonation => String::from("impersonation"),
    };
    AuthError::Unsupported { name }
}

/// Checks that `certificate_pem` holds at least one certificate and `key_pem` a private
/// key (PEM decoding only; the TLS handshake checks the rest).
pub(super) fn check_identity(
    certificate_pem: &SecretString,
    key_pem: &SecretString,
) -> Result<(), ()> {
    let mut certificates = 0;
    for certificate in CertificateDer::pem_slice_iter(certificate_pem.expose_secret().as_bytes()) {
        certificate.map_err(|_| ())?;
        certificates += 1;
    }
    if certificates == 0 {
        return Err(());
    }
    PrivateKeyDer::from_pem_slice(key_pem.expose_secret().as_bytes())
        .map(drop)
        .map_err(|_| ())
}

/// Reads and trims a token file.
fn read_token_file(path: &Path) -> Result<SecretString, AuthError> {
    let content = read_text(path)?;
    let token = content.trim();
    if token.is_empty() {
        return Err(unreadable(path));
    }
    Ok(SecretString::from(token))
}

/// The text of `path`, wiped once it is dropped. Only a regular file, of a limited size: the
/// connection waits for it.
fn read_text(path: &Path) -> Result<Zeroizing<String>, AuthError> {
    read_capped(path)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(Zeroizing::new)
        .ok_or_else(|| unreadable(path))
}

fn unreadable(path: &Path) -> AuthError {
    AuthError::CredentialsUnreadable {
        path: Some(path.to_path_buf()),
    }
}

/// The PEM text of `source`.
fn read_pem(source: &PemSource) -> Result<SecretString, AuthError> {
    match source {
        PemSource::Inline(pem) => Ok(pem.clone()),
        PemSource::File(path) => read_text(path).map(|pem| SecretString::from(pem.as_str())),
    }
}

/// The file of `source`, if it is one.
fn pem_path(source: &PemSource) -> Option<&Path> {
    match source {
        PemSource::Inline(_) => None,
        PemSource::File(path) => Some(path),
    }
}

/// Whether two credentials hold the same token and identity.
pub(super) fn same_secrets(left: &Credentials, right: &Credentials) -> bool {
    let bearer = |credentials: &Credentials| {
        credentials
            .bearer
            .as_ref()
            .map(|token| token.expose_secret().to_string())
    };
    let identity = |credentials: &Credentials| {
        credentials.client_identity.as_ref().map(|identity| {
            (
                identity.certificate_pem.expose_secret().to_string(),
                identity.key_pem.expose_secret().to_string(),
            )
        })
    };
    bearer(left) == bearer(right) && identity(left) == identity(right)
}

/// A source whose credentials come (at least partly) from files.
///
/// The files are read on the first [`CredentialSource::current`] and again on each
/// [`CredentialSource::refresh`]. The serial increases only when the content changed, so
/// that the transport does not rebuild its TLS connector for nothing. A failure is
/// latched until [`RefreshReason::UserRetry`].
pub(super) struct FileCredentialSource {
    auth: AuthSpec,
    state: Mutex<FileState>,
    progress: watch::Sender<AuthProgress>,
}

/// The cache of a [`FileCredentialSource`].
#[derive(Default)]
struct FileState {
    cached: Option<Credentials>,
    failure: Option<AuthError>,
    serial: u64,
}

impl FileCredentialSource {
    /// A source that reads the files of `auth` when credentials are first needed.
    pub(super) fn new(auth: AuthSpec) -> Self {
        let (progress, _) = watch::channel(AuthProgress::Idle);
        FileCredentialSource {
            auth,
            state: Mutex::new(FileState::default()),
            progress,
        }
    }

    /// Reads the files now and updates the cache (the state lock is held by the caller,
    /// which makes reads single flight).
    fn read(&self, state: &mut FileState) -> Result<Credentials, AuthError> {
        match read_static_credentials(&self.auth) {
            Ok(mut credentials) => {
                let unchanged = state
                    .cached
                    .as_ref()
                    .is_some_and(|cached| same_secrets(cached, &credentials));
                if !unchanged {
                    state.serial += 1;
                }
                credentials.serial = state.serial;
                state.cached = Some(credentials.clone());
                state.failure = None;
                self.progress.send_replace(AuthProgress::Idle);
                Ok(credentials)
            }
            Err(error) => {
                tracing::warn!(code = %error.code(), "credentials file could not be read");
                state.cached = None;
                state.failure = Some(error.clone());
                self.progress.send_replace(AuthProgress::Failed {
                    code: error.code(),
                    params: error.params(),
                    // No plugin: no stderr.
                    stderr_tail: Vec::new(),
                });
                Err(error)
            }
        }
    }
}

impl CredentialSource for FileCredentialSource {
    fn current(&self) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        let mut state = lock(&self.state);
        let result = if let Some(failure) = &state.failure {
            Err(failure.clone())
        } else if let Some(cached) = &state.cached {
            Ok(cached.clone())
        } else {
            self.read(&mut state)
        };
        drop(state);
        Box::pin(async move { result })
    }

    fn refresh(&self, reason: RefreshReason) -> BoxFuture<'_, Result<Credentials, AuthError>> {
        let mut state = lock(&self.state);
        let result = match &state.failure {
            Some(failure) if reason != RefreshReason::UserRetry => Err(failure.clone()),
            _ => self.read(&mut state),
        };
        drop(state);
        Box::pin(async move { result })
    }

    fn cancel(&self) {}

    fn progress(&self) -> watch::Receiver<AuthProgress> {
        self.progress.subscribe()
    }
}
