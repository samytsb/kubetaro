//! The rustls client configuration of a context: which roots are trusted, the name the
//! server certificate is checked against, and the client certificate (mutual TLS).

use std::fmt;
use std::sync::{Arc, OnceLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use secrecy::ExposeSecret;

use crate::live::{AuthError, ClientIdentity, ClusterTarget, TransportError, TrustAnchors};

/// The system roots, read once per process (reading them is slow on macOS). Only a
/// successful read is kept, so a failure is retried by the next transport.
static SYSTEM_ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();

/// What every TLS connection of one context shares; the client certificate is added
/// per connector ([`TlsSettings::client_config`]).
#[derive(Clone)]
pub(crate) struct TlsSettings {
    provider: Arc<CryptoProvider>,
    trust: Trust,
    /// `tls-server-name`, replacing the host of the server URL for SNI and verification.
    server_name: Option<ServerName<'static>>,
    /// `scheme://host:port` of the server, for error messages.
    server: String,
}

/// How the server certificate is checked.
#[derive(Clone)]
enum Trust {
    /// Against these roots (the kubeconfig CA, or the system roots).
    Roots(Arc<RootCertStore>),
    /// Not at all (`insecure-skip-tls-verify: true`).
    AcceptAny,
}

impl TlsSettings {
    /// Reads the trust settings of `target`: loads the CA bundle (or the system roots)
    /// and checks `tls-server-name`.
    pub(crate) fn new(target: &ClusterTarget) -> Result<Self, TransportError> {
        let server = target.server_for_display();
        let tls_error = |reason: &str| TransportError::Tls {
            server: server.clone(),
            reason: reason.to_string(),
        };
        let trust = if target.is_insecure() {
            Trust::AcceptAny
        } else {
            match &target.trust {
                TrustAnchors::System => Trust::Roots(system_roots().map_err(|reason| {
                    tls_error(&format!(
                        "cannot read the system root certificates: {reason}"
                    ))
                })?),
                TrustAnchors::Bundle(bundle) => {
                    let certificates = bundle
                        .certificates()
                        .map_err(|_| tls_error("the CA bundle holds no valid PEM certificate"))?;
                    let mut roots = RootCertStore::empty();
                    for certificate in certificates {
                        roots
                            .add(certificate)
                            .map_err(|_| tls_error("the CA bundle holds an invalid certificate"))?;
                    }
                    Trust::Roots(Arc::new(roots))
                }
            }
        };
        let server_name = match &target.tls_server_name {
            Some(name) => Some(
                ServerName::try_from(name.clone())
                    .map_err(|_| tls_error("tls-server-name is not a valid host name"))?,
            ),
            None => None,
        };
        Ok(TlsSettings {
            provider: Arc::new(rustls::crypto::ring::default_provider()),
            trust,
            server_name,
            server,
        })
    }

    /// The `tls-server-name` override, if any.
    pub(crate) fn server_name(&self) -> Option<&ServerName<'static>> {
        self.server_name.as_ref()
    }

    /// A rustls client configuration, with `identity` as the client certificate.
    ///
    /// ALPN is set by the hyper-rustls connector (`h2`, then `http/1.1`).
    pub(crate) fn client_config(
        &self,
        identity: Option<&ClientIdentity>,
    ) -> Result<ClientConfig, TransportError> {
        let builder = ClientConfig::builder_with_provider(Arc::clone(&self.provider))
            .with_safe_default_protocol_versions()
            .map_err(|error| TransportError::Tls {
                server: self.server.clone(),
                reason: error.to_string(),
            })?;
        let builder = match &self.trust {
            Trust::Roots(roots) => builder.with_root_certificates(Arc::clone(roots)),
            Trust::AcceptAny => builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCertificate {
                    provider: Arc::clone(&self.provider),
                })),
        };
        match identity {
            None => Ok(builder.with_no_client_auth()),
            Some(identity) => {
                let (chain, key) = parse_identity(identity)?;
                builder
                    .with_client_auth_cert(chain, key)
                    .map_err(|_| unreadable_identity())
            }
        }
    }
}

impl fmt::Debug for TlsSettings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let trust = match &self.trust {
            Trust::Roots(roots) => format!("{} roots", roots.len()),
            Trust::AcceptAny => String::from("insecure"),
        };
        formatter
            .debug_struct("TlsSettings")
            .field("trust", &trust)
            .field("server_name", &self.server_name)
            .finish_non_exhaustive()
    }
}

/// Reads the system roots once (rustls-native-certs).
fn system_roots() -> Result<Arc<RootCertStore>, String> {
    if let Some(roots) = SYSTEM_ROOTS.get() {
        return Ok(Arc::clone(roots));
    }
    let loaded = rustls_native_certs::load_native_certs();
    let mut roots = RootCertStore::empty();
    let (added, _ignored) = roots.add_parsable_certificates(loaded.certs);
    if added == 0 {
        return Err(match loaded.errors.first() {
            Some(error) => error.to_string(),
            None => String::from("no certificate found"),
        });
    }
    let roots = Arc::new(roots);
    Ok(Arc::clone(SYSTEM_ROOTS.get_or_init(|| roots)))
}

/// The certificate chain and the private key of a client identity.
fn parse_identity(
    identity: &ClientIdentity,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), TransportError> {
    let chain = CertificateDer::pem_slice_iter(identity.certificate_pem.expose_secret().as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unreadable_identity())?;
    if chain.is_empty() {
        return Err(unreadable_identity());
    }
    let key = PrivateKeyDer::from_pem_slice(identity.key_pem.expose_secret().as_bytes())
        .map_err(|_| unreadable_identity())?;
    Ok((chain, key))
}

/// A client certificate or key that cannot be used (`auth.credentials_unreadable`).
/// The file is not known here: the credential source read it.
fn unreadable_identity() -> TransportError {
    TransportError::Credentials(AuthError::CredentialsUnreadable { path: None })
}

/// The verifier of `insecure-skip-tls-verify: true`: any server certificate is
/// accepted, but the handshake signatures are still checked (the server must hold the
/// key of the certificate it shows).
#[derive(Debug)]
struct AcceptAnyServerCertificate {
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for AcceptAnyServerCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;
    use crate::live::{CaBundle, TlsVerification};

    #[test]
    fn a_bundle_without_certificate_is_a_tls_error() {
        let mut target = ClusterTarget::new("https://k8s.test:6443");
        target.trust = TrustAnchors::Bundle(CaBundle::from_pem("not a certificate"));
        let error = TlsSettings::new(&target).err();
        assert!(
            matches!(&error, Some(TransportError::Tls { server, .. }) if server == "https://k8s.test:6443"),
            "{error:?}"
        );
    }

    #[test]
    fn an_insecure_target_needs_no_roots() {
        let mut target = ClusterTarget::new("https://k8s.test:6443");
        target.tls_verification = TlsVerification::InsecureSkipVerify;
        target.trust = TrustAnchors::Bundle(CaBundle::from_pem("ignored"));
        let settings = TlsSettings::new(&target);
        assert!(settings.is_ok());
        assert!(format!("{settings:?}").contains("insecure"));
    }

    #[test]
    fn an_invalid_server_name_is_refused() {
        let mut target = ClusterTarget::new("https://k8s.test:6443");
        target.tls_verification = TlsVerification::InsecureSkipVerify;
        target.tls_server_name = Some(String::from("not a name"));
        assert!(matches!(
            TlsSettings::new(&target),
            Err(TransportError::Tls { .. })
        ));
    }

    #[test]
    fn an_unusable_client_identity_is_unreadable_credentials() {
        let mut target = ClusterTarget::new("https://k8s.test:6443");
        target.tls_verification = TlsVerification::InsecureSkipVerify;
        let settings = TlsSettings::new(&target).ok();
        let identity = ClientIdentity {
            certificate_pem: SecretString::from("witness-cert"),
            key_pem: SecretString::from("witness-key"),
        };
        let error = settings.map(|settings| settings.client_config(Some(&identity)).err());
        assert_eq!(
            error,
            Some(Some(TransportError::Credentials(
                AuthError::CredentialsUnreadable { path: None }
            )))
        );
    }
}
