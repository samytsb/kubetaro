//! Where to connect: the cluster part of a kubeconfig context, after resolution
//! (files read, base64 decoded, relative paths made absolute).
//!
//! Produced by the `kubeconfig` module, consumed by the `transport` module (TLS,
//! proxies) and by the `identity` module (partition key: server URL, CA fingerprint or
//! system-trust marker, insecure marker).

use std::fmt;

use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use secrecy::{ExposeSecret, SecretString};
use thiserror::Error;

/// The API server of a context and how to trust it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterTarget {
    /// The `server` URL of the kubeconfig cluster, for example `https://10.0.0.1:6443`
    /// or `https://rancher.example/k8s/clusters/c-abc` (a path prefix is kept). Never
    /// ends with `/`. Request paths of [`crate::live::ApiRequest`] are appended to it.
    /// The `kubeconfig` module refuses a URL with user information (`user:pass@`), so
    /// this field is safe in `Debug` output and logs.
    pub server: String,
    /// Which certificate authorities sign the server certificate.
    pub trust: TrustAnchors,
    /// Whether the server certificate is verified (`insecure-skip-tls-verify`).
    pub tls_verification: TlsVerification,
    /// `tls-server-name` of the kubeconfig: the name checked against the server
    /// certificate (and sent as SNI) instead of the host of `server`.
    pub tls_server_name: Option<String>,
    /// `proxy-url` of the kubeconfig. When set it wins over the proxy environment
    /// ([`ProxyEnv`]), like kubectl.
    pub proxy_url: Option<ProxyUrl>,
}

impl ClusterTarget {
    /// A target that trusts the system roots, verifies TLS and uses no explicit proxy.
    pub fn new(server: impl Into<String>) -> Self {
        let mut server = server.into();
        while server.ends_with('/') {
            server.pop();
        }
        ClusterTarget {
            server,
            trust: TrustAnchors::System,
            tls_verification: TlsVerification::Verify,
            tls_server_name: None,
            proxy_url: None,
        }
    }

    /// The server URL to show in a message (`kd_api::codes::param::SERVER`): scheme,
    /// host and port, without any user information or path.
    pub fn server_for_display(&self) -> String {
        match self.server.parse::<http::Uri>() {
            Ok(uri) => {
                let scheme = uri.scheme_str().unwrap_or("https");
                let host = uri.host().unwrap_or_default();
                match uri.port_u16() {
                    Some(port) => format!("{scheme}://{host}:{port}"),
                    None => format!("{scheme}://{host}"),
                }
            }
            Err(_) => String::from("<invalid server URL>"),
        }
    }

    /// Whether TLS verification is turned off (the permanent badge and the partition
    /// marker, `Code::AuthTlsVerificationDisabled`).
    pub fn is_insecure(&self) -> bool {
        self.tls_verification == TlsVerification::InsecureSkipVerify
    }
}

/// The certificate authorities trusted for the server certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustAnchors {
    /// The kubeconfig gives no CA: the system roots (rustls-native-certs). The
    /// partition key then uses the "system trust" marker.
    System,
    /// `certificate-authority-data` (decoded) or the content of the
    /// `certificate-authority` file: only these roots are trusted, like kubectl.
    Bundle(CaBundle),
}

/// Whether the server certificate is verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsVerification {
    /// Normal verification against [`TrustAnchors`].
    Verify,
    /// `insecure-skip-tls-verify: true`: no verification at all (own partition
    /// marker and a permanent badge).
    InsecureSkipVerify,
}

/// A PEM bundle of CA certificates. Not a secret: CA certificates are public.
#[derive(Clone, PartialEq, Eq)]
pub struct CaBundle {
    pem: Vec<u8>,
}

/// A CA bundle that holds no usable certificate.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the CA bundle holds no valid PEM certificate")]
pub struct CaBundleError;

impl CaBundle {
    /// Wraps PEM text (one or more `CERTIFICATE` blocks). The content is checked by
    /// [`CaBundle::certificates`].
    pub fn from_pem(pem: impl Into<Vec<u8>>) -> Self {
        CaBundle { pem: pem.into() }
    }

    /// The PEM bytes as given.
    pub fn pem(&self) -> &[u8] {
        &self.pem
    }

    /// The DER certificates of the bundle, in order. Used by the transport (root store)
    /// and by the identity module (CA fingerprint of the partition key).
    ///
    /// Other PEM sections are skipped; a bundle without any certificate is an error.
    pub fn certificates(&self) -> Result<Vec<CertificateDer<'static>>, CaBundleError> {
        let mut certificates = Vec::new();
        for certificate in CertificateDer::pem_slice_iter(&self.pem) {
            certificates.push(certificate.map_err(|_| CaBundleError)?);
        }
        if certificates.is_empty() {
            return Err(CaBundleError);
        }
        Ok(certificates)
    }
}

impl fmt::Debug for CaBundle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CaBundle")
            .field("pem_len", &self.pem.len())
            .finish()
    }
}

/// A proxy URL. It may hold basic-auth credentials (`http://user:pass@proxy:3128`), so it
/// is kept as a secret and its `Debug` form shows nothing of it.
#[derive(Clone)]
pub struct ProxyUrl(SecretString);

impl ProxyUrl {
    /// Wraps a proxy URL as written in the kubeconfig or the environment.
    pub fn new(url: impl Into<String>) -> Self {
        ProxyUrl(SecretString::from(url.into()))
    }

    /// The URL, for the transport only. Never log or display it.
    pub fn expose_url(&self) -> &str {
        self.0.expose_secret()
    }
}

impl PartialEq for ProxyUrl {
    fn eq(&self, other: &Self) -> bool {
        self.expose_url() == other.expose_url()
    }
}

impl Eq for ProxyUrl {}

impl fmt::Debug for ProxyUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ProxyUrl(<redacted>)")
    }
}

/// The proxy variables of the resolved environment (proxies come from the
/// environment read from the login shell, not from the app process).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyEnv {
    /// `HTTPS_PROXY` (or `https_proxy`).
    pub https_proxy: Option<ProxyUrl>,
    /// `HTTP_PROXY` (or `http_proxy`), for `http://` servers.
    pub http_proxy: Option<ProxyUrl>,
    /// `NO_PROXY` (or `no_proxy`): comma-separated hosts, domains and CIDRs. Not secret.
    pub no_proxy: Option<String>,
}

impl ProxyEnv {
    /// No proxy variable at all.
    pub fn none() -> Self {
        ProxyEnv::default()
    }

    /// Reads the proxy variables through `lookup` (for example
    /// `|name| resolved_env.get_exposed(name)`): the upper-case name first, then the
    /// lower-case one. Empty values count as absent.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let read = |upper: &str, lower: &str| {
            lookup(upper)
                .filter(|value| !value.is_empty())
                .or_else(|| lookup(lower).filter(|value| !value.is_empty()))
        };
        ProxyEnv {
            https_proxy: read("HTTPS_PROXY", "https_proxy").map(ProxyUrl::new),
            http_proxy: read("HTTP_PROXY", "http_proxy").map(ProxyUrl::new),
            no_proxy: read("NO_PROXY", "no_proxy"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_form_drops_user_information_and_path() {
        let target = ClusterTarget::new("https://k8s.example:6443/prefix/");
        assert_eq!(target.server, "https://k8s.example:6443/prefix");
        assert_eq!(target.server_for_display(), "https://k8s.example:6443");
        let with_user = ClusterTarget::new("https://user@k8s.example");
        assert_eq!(with_user.server_for_display(), "https://k8s.example");
    }

    #[test]
    fn proxy_url_debug_is_redacted() {
        let proxy = ProxyUrl::new("http://user:witness-pass@proxy:3128");
        assert!(!format!("{proxy:?}").contains("witness"));
        let env = ProxyEnv::from_lookup(|name| {
            (name == "https_proxy").then(|| "http://user:witness-pass@proxy:3128".to_string())
        });
        assert!(!format!("{env:?}").contains("witness"));
        assert_eq!(env.https_proxy, Some(proxy));
    }

    #[test]
    fn a_bundle_without_certificate_is_refused() {
        assert_eq!(
            CaBundle::from_pem("not pem").certificates(),
            Err(CaBundleError)
        );
    }
}
