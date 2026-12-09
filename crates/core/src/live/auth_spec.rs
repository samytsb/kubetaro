//! What the kubeconfig `user` asks for, after resolution (files named but not read,
//! base64 decoded, relative paths made absolute).
//!
//! Produced by the `kubeconfig` module, turned into a [`crate::live::CredentialSource`]
//! by the `auth` module, and hashed (non-secret fields only) by the `identity` module for
//! the partition key.
//!
//! Every value that could be a secret is a [`SecretString`], whose `Debug` form is
//! `[REDACTED]`: deriving `Debug` on these types is safe.

use std::path::{Path, PathBuf};

use kd_api::codes::param;
use kd_api::{Code, Params};
use secrecy::SecretString;

use super::{HasCode, params_of};

/// The authentication methods of one kubeconfig user. Several can be set at once, like
/// kubectl: a client certificate goes in the TLS handshake, a bearer token in the
/// `Authorization` header.
///
/// Rules applied by the `kubeconfig` module while building it (kubectl rules):
/// - `token` wins over `tokenFile` (one [`BearerSource`] only);
/// - `exec` and a bearer token: the plugin wins (client-go uses the plugin token);
/// - `auth-provider` and `username`/`password` are never used; they become
///   [`UnsupportedAuth`] (the password value is skipped without being allocated).
#[derive(Debug, Clone, Default)]
pub struct AuthSpec {
    /// `token` or `tokenFile`.
    pub bearer: Option<BearerSource>,
    /// `client-certificate(-data)` and `client-key(-data)`.
    pub client_certificate: Option<ClientCertificateSource>,
    /// `exec`: a credential plugin.
    pub exec: Option<ExecSpec>,
    /// A method the app does not support. When set, the `auth` module fails with its
    /// code before any request (oidc points to kubelogin).
    pub unsupported: Option<UnsupportedAuth>,
}

/// The kind of authentication, for the diagnostic report ("type d'auth") and the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthMethod {
    /// No credentials (anonymous).
    Anonymous,
    /// A static bearer token from the kubeconfig.
    Token,
    /// A bearer token read from a file (re-read on refresh).
    TokenFile,
    /// A client certificate.
    ClientCertificate,
    /// An exec credential plugin.
    Exec,
    /// An unsupported method.
    Unsupported,
}

impl AuthSpec {
    /// No credentials at all.
    pub fn anonymous() -> Self {
        AuthSpec::default()
    }

    /// The main method, for display: unsupported first, then exec, client certificate,
    /// token file and token.
    pub fn method(&self) -> AuthMethod {
        if self.unsupported.is_some() {
            AuthMethod::Unsupported
        } else if self.exec.is_some() {
            AuthMethod::Exec
        } else if self.client_certificate.is_some() {
            AuthMethod::ClientCertificate
        } else {
            match self.bearer {
                Some(BearerSource::File(_)) => AuthMethod::TokenFile,
                Some(BearerSource::Inline(_)) => AuthMethod::Token,
                None => AuthMethod::Anonymous,
            }
        }
    }
}

/// Where a bearer token comes from.
#[derive(Debug, Clone)]
pub enum BearerSource {
    /// `token`: the token itself.
    Inline(SecretString),
    /// `tokenFile`: an absolute path; the file is read when credentials are needed and
    /// read again on refresh (projected service account tokens rotate).
    File(PathBuf),
}

/// A client certificate and its private key.
#[derive(Debug, Clone)]
pub struct ClientCertificateSource {
    /// `client-certificate-data` (decoded PEM) or `client-certificate` (path).
    pub certificate: PemSource,
    /// `client-key-data` (decoded PEM) or `client-key` (path).
    pub key: PemSource,
}

/// PEM text given inline or by file.
#[derive(Debug, Clone)]
pub enum PemSource {
    /// PEM text, already decoded from the kubeconfig base64.
    Inline(SecretString),
    /// An absolute path to a PEM file, read when credentials are needed.
    File(PathBuf),
}

/// An `exec` credential plugin (`client.authentication.k8s.io`).
#[derive(Debug, Clone)]
pub struct ExecSpec {
    /// `apiVersion` of the `ExecCredential` exchanged with the plugin, for example
    /// `client.authentication.k8s.io/v1` or `client.authentication.k8s.io/v1beta1`.
    pub api_version: String,
    /// `command` as resolved by the `kubeconfig` module: an absolute path when the
    /// kubeconfig gives a path (a relative path is resolved against the directory of
    /// the kubeconfig file, like client-go), or a bare name looked up later on the
    /// resolved PATH by the `auth` module. Not a secret: shown as the plugin name.
    pub command: String,
    /// `args`: may hold secrets.
    pub args: Vec<SecretString>,
    /// `env`: extra environment variables for the plugin; values may hold secrets.
    pub env: Vec<ExecEnvVar>,
    /// `interactiveMode`.
    pub interactive_mode: ExecInteractiveMode,
    /// `provideClusterInfo`: whether `KUBERNETES_EXEC_INFO` carries the cluster.
    pub provide_cluster_info: bool,
    /// `installHint`: shown when the plugin is not found. Not a secret.
    pub install_hint: Option<String>,
}

impl ExecSpec {
    /// The plugin name for messages (`kd_api::codes::param::PLUGIN`): the last path
    /// component of the command, for example `aws` or `gke-gcloud-auth-plugin`.
    pub fn plugin_name(&self) -> String {
        Path::new(&self.command)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&self.command)
            .to_string()
    }
}

/// One `env` entry of an exec plugin.
#[derive(Debug, Clone)]
pub struct ExecEnvVar {
    /// The variable name (for example `AWS_PROFILE`).
    pub name: String,
    /// The value; may hold a secret.
    pub value: SecretString,
}

/// `interactiveMode` of an exec plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecInteractiveMode {
    /// `Never`: the plugin never reads stdin.
    Never,
    /// `IfAvailable` (the default when absent in `v1beta1`).
    IfAvailable,
    /// `Always`: the plugin needs a TTY; the app offers to run it in a terminal
    /// (`Code::AuthPluginNeedsTty`).
    Always,
}

/// An authentication method the app does not support.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsupportedAuth {
    /// `auth-provider: { name: ... }` (oidc, gcp, azure).
    AuthProvider {
        /// The provider name.
        name: String,
    },
    /// `username` and `password` (basic auth).
    BasicAuth,
    /// Impersonation (`as`, `as-uid`, `as-groups`, `as-user-extra`). Refused rather than
    /// ignored: ignoring it would make the app act as another identity than the one the
    /// kubeconfig asks for.
    Impersonation,
}

impl HasCode for UnsupportedAuth {
    fn code(&self) -> Code {
        match self {
            UnsupportedAuth::AuthProvider { name } if name == "oidc" => Code::AuthOidcUnsupported,
            UnsupportedAuth::AuthProvider { .. }
            | UnsupportedAuth::BasicAuth
            | UnsupportedAuth::Impersonation => Code::AuthProviderUnsupported,
        }
    }

    fn params(&self) -> Params {
        let name = match self {
            UnsupportedAuth::AuthProvider { name } => name.clone(),
            UnsupportedAuth::BasicAuth => String::from("basic-auth"),
            UnsupportedAuth::Impersonation => String::from("impersonation"),
        };
        params_of([(param::NAME, Some(name))])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_secret_values() {
        let spec = AuthSpec {
            bearer: Some(BearerSource::Inline(SecretString::from("witness-token"))),
            client_certificate: Some(ClientCertificateSource {
                certificate: PemSource::Inline(SecretString::from("witness-cert")),
                key: PemSource::Inline(SecretString::from("witness-key")),
            }),
            exec: Some(ExecSpec {
                api_version: "client.authentication.k8s.io/v1".to_string(),
                command: "/usr/local/bin/aws".to_string(),
                args: vec![SecretString::from("witness-arg")],
                env: vec![ExecEnvVar {
                    name: "AWS_PROFILE".to_string(),
                    value: SecretString::from("witness-env"),
                }],
                interactive_mode: ExecInteractiveMode::IfAvailable,
                provide_cluster_info: false,
                install_hint: None,
            }),
            unsupported: None,
        };
        let debug = format!("{spec:?}");
        assert!(!debug.contains("witness"), "{debug}");
        assert_eq!(spec.method(), AuthMethod::Exec);
        assert_eq!(
            spec.exec.as_ref().map(ExecSpec::plugin_name).as_deref(),
            Some("aws")
        );
    }

    #[test]
    fn oidc_has_its_own_code() {
        let oidc = UnsupportedAuth::AuthProvider {
            name: "oidc".to_string(),
        };
        assert_eq!(oidc.code(), Code::AuthOidcUnsupported);
        assert_eq!(
            UnsupportedAuth::BasicAuth.code(),
            Code::AuthProviderUnsupported
        );
    }
}
