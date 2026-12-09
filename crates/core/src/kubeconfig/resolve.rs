//! From the raw cluster and user entries to [`ClusterTarget`] and [`AuthSpec`].

use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use secrecy::zeroize::Zeroizing;
use secrecy::{ExposeSecret, SecretString};

use super::KubeconfigError;
use super::files::read_capped;
use super::raw::{RawCluster, RawExec, RawUser, SecretField};
use crate::live::{
    AuthSpec, BearerSource, CaBundle, ClientCertificateSource, ClusterTarget, ExecEnvVar,
    ExecInteractiveMode, ExecSpec, PemSource, ProxyUrl, TlsVerification, TrustAnchors,
    UnsupportedAuth,
};

/// A named entry of one file, with where it was defined (for paths and error locations).
#[derive(Clone)]
pub(super) struct Defined<T> {
    /// The value (`cluster`, `user` object); empty when the YAML gave none.
    pub(super) value: T,
    /// The absolute path of the file that defined it.
    pub(super) file: PathBuf,
    /// The position in the list of that file (`users[2]`).
    pub(super) index: usize,
}

impl<T> Defined<T> {
    /// An `Invalid` error for `field` of this entry, as `<list>[<index>].<field>`.
    fn invalid(&self, list: &str, field: &str) -> KubeconfigError {
        KubeconfigError::Invalid {
            path: self.file.clone(),
            location: Some(format!("{list}[{}].{field}", self.index)),
        }
    }

    /// Resolves `value` against the directory of the defining file, unless absolute.
    /// `.` components are dropped (`./bin/plugin` gives `<dir>/bin/plugin`); `..` is kept,
    /// since it may cross a symbolic link.
    fn resolve_path(&self, value: &str) -> PathBuf {
        let path = Path::new(value);
        let joined = match self.file.parent() {
            Some(dir) if !path.is_absolute() => dir.join(path),
            _ => path.to_path_buf(),
        };
        joined
            .components()
            .filter(|component| *component != Component::CurDir)
            .collect()
    }
}

/// A non-empty string field.
fn non_empty(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// A non-empty secret field.
fn non_empty_secret(value: &Option<SecretField>) -> Option<&SecretString> {
    value
        .as_ref()
        .map(|field| &field.0)
        .filter(|secret| !secret.expose_secret().trim().is_empty())
}

/// Checks a server URL and returns it without trailing `/`: `http` or `https`, a host,
/// no user information, no query and no fragment.
pub(super) fn valid_server(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.contains('#') {
        return None;
    }
    let uri: http::Uri = raw.parse().ok()?;
    let scheme_ok = matches!(uri.scheme_str(), Some("https" | "http"));
    let authority = uri.authority()?;
    let host_ok = !authority.host().is_empty();
    if !scheme_ok || !host_ok || authority.as_str().contains('@') || uri.query().is_some() {
        return None;
    }
    Some(ClusterTarget::new(raw).server)
}

/// The server URL to show in the picker: the URL itself when valid, else only its scheme,
/// host and port (never user information), else nothing.
pub(super) fn server_for_picker(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(valid) = valid_server(raw) {
        return Some(valid);
    }
    raw.parse::<http::Uri>()
        .ok()
        .filter(|uri| uri.host().is_some_and(|host| !host.is_empty()))
        .map(|_| ClusterTarget::new(raw).server_for_display())
}

/// Builds the target of `cluster` for `context`.
pub(super) fn cluster_target(
    context: &str,
    cluster: &Defined<RawCluster>,
) -> Result<ClusterTarget, KubeconfigError> {
    const LIST: &str = "clusters";
    let raw = &cluster.value;
    let server = non_empty(&raw.server)
        .and_then(valid_server)
        .ok_or_else(|| KubeconfigError::InvalidServer {
            context: context.to_string(),
            path: cluster.file.clone(),
        })?;
    let mut target = ClusterTarget::new(server);

    // `certificate-authority-data` wins over `certificate-authority`, like kubectl.
    let bundle = if let Some(data) = non_empty(&raw.certificate_authority_data) {
        let pem = decode_base64(data)
            .ok_or_else(|| cluster.invalid(LIST, "cluster.certificate-authority-data"))?;
        Some((
            CaBundle::from_pem(pem.to_vec()),
            "cluster.certificate-authority-data",
        ))
    } else if let Some(file) = non_empty(&raw.certificate_authority) {
        let path = cluster.resolve_path(file);
        let pem = read_capped(&path)
            .map_err(|_| KubeconfigError::ReferencedFileUnreadable { path: path.clone() })?;
        Some((CaBundle::from_pem(pem), "cluster.certificate-authority"))
    } else {
        None
    };
    let insecure = raw.insecure_skip_tls_verify.unwrap_or(false);
    match bundle {
        Some(_) if insecure => {
            // kubectl refuses a root certificate together with the insecure flag.
            return Err(cluster.invalid(LIST, "cluster.insecure-skip-tls-verify"));
        }
        Some((bundle, field)) => {
            if bundle.certificates().is_err() {
                return Err(cluster.invalid(LIST, field));
            }
            target.trust = TrustAnchors::Bundle(bundle);
        }
        None => {}
    }
    if insecure {
        target.tls_verification = TlsVerification::InsecureSkipVerify;
    }
    target.tls_server_name = non_empty(&raw.tls_server_name).map(str::to_string);
    target.proxy_url =
        non_empty_secret(&raw.proxy_url).map(|url| ProxyUrl::new(url.expose_secret().trim()));
    Ok(target)
}

/// Builds the authentication of `user` (kubectl rules, see [`AuthSpec`]).
pub(super) fn auth_spec(user: &Defined<RawUser>) -> Result<AuthSpec, KubeconfigError> {
    const LIST: &str = "users";
    let raw = &user.value;
    let mut spec = AuthSpec::anonymous();

    // `token` wins over `tokenFile`.
    spec.bearer = if let Some(token) = non_empty_secret(&raw.token) {
        Some(BearerSource::Inline(token.clone()))
    } else {
        non_empty(&raw.token_file).map(|file| BearerSource::File(user.resolve_path(file)))
    };

    // `*-data` wins over the file, like kubectl; the certificate needs its key.
    let certificate = pem_source(user, &raw.client_certificate_data, &raw.client_certificate)
        .map_err(|()| user.invalid(LIST, "user.client-certificate-data"))?;
    let key = pem_source(user, &raw.client_key_data, &raw.client_key)
        .map_err(|()| user.invalid(LIST, "user.client-key-data"))?;
    spec.client_certificate = match (certificate, key) {
        (Some(certificate), Some(key)) => Some(ClientCertificateSource { certificate, key }),
        (Some(_), None) => return Err(user.invalid(LIST, "user.client-key")),
        (None, Some(_)) => return Err(user.invalid(LIST, "user.client-certificate")),
        (None, None) => None,
    };

    if let Some(exec) = &raw.exec {
        spec.exec = Some(exec_spec(user, exec)?);
        // The plugin token wins over a kubeconfig token (client-go).
        spec.bearer = None;
    }

    spec.unsupported = unsupported(raw, &spec);
    Ok(spec)
}

/// The unsupported method of `raw`, if any: `auth-provider` (always), impersonation
/// (refused rather than silently ignored: the app would act as another identity), basic
/// auth when no other method is set.
fn unsupported(raw: &RawUser, spec: &AuthSpec) -> Option<UnsupportedAuth> {
    if let Some(provider) = &raw.auth_provider {
        let name = non_empty(&provider.name).unwrap_or("unknown").to_string();
        return Some(UnsupportedAuth::AuthProvider { name });
    }
    if raw.impersonates() {
        return Some(UnsupportedAuth::Impersonation);
    }
    let other_method =
        spec.bearer.is_some() || spec.client_certificate.is_some() || spec.exec.is_some();
    let basic_auth = raw.username.is_some() || raw.password.is_some();
    (basic_auth && !other_method).then_some(UnsupportedAuth::BasicAuth)
}

/// A PEM given as base64 data (decoded) or as a file (resolved path). `Err` when the data
/// is not valid base64 or not UTF-8.
fn pem_source(
    user: &Defined<RawUser>,
    data: &Option<SecretField>,
    file: &Option<String>,
) -> Result<Option<PemSource>, ()> {
    if let Some(data) = non_empty_secret(data) {
        let decoded = decode_base64(data.expose_secret()).ok_or(())?;
        let text = std::str::from_utf8(&decoded).map_err(|_| ())?;
        return Ok(Some(PemSource::Inline(SecretString::from(text))));
    }
    Ok(non_empty(file).map(|file| PemSource::File(user.resolve_path(file))))
}

/// Decodes standard base64, ignoring line breaks and spaces like Go's decoder. The
/// buffers are wiped when dropped (the data can be a private key).
fn decode_base64(data: &str) -> Option<Zeroizing<Vec<u8>>> {
    let compact: Zeroizing<Vec<u8>> = Zeroizing::new(
        data.bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect(),
    );
    STANDARD.decode(compact.as_slice()).ok().map(Zeroizing::new)
}

/// Builds the exec plugin spec.
fn exec_spec(user: &Defined<RawUser>, raw: &RawExec) -> Result<ExecSpec, KubeconfigError> {
    const LIST: &str = "users";
    let api_version = non_empty(&raw.api_version)
        .ok_or_else(|| user.invalid(LIST, "user.exec.apiVersion"))?
        .to_string();
    let command = non_empty(&raw.command).ok_or_else(|| user.invalid(LIST, "user.exec.command"))?;
    // A command with a path separator is resolved against the kubeconfig directory,
    // like client-go; a bare name is looked up on PATH later by the auth module.
    let has_separator = command.contains('/') || command.contains(MAIN_SEPARATOR);
    let command = if has_separator {
        user.resolve_path(command).display().to_string()
    } else {
        command.to_string()
    };
    let args = raw.args.iter().flatten().map(|arg| arg.0.clone()).collect();
    let mut env = Vec::new();
    for (position, variable) in raw.env.iter().flatten().enumerate() {
        let name = non_empty(&variable.name)
            .ok_or_else(|| user.invalid(LIST, &format!("user.exec.env[{position}].name")))?;
        let value = variable
            .value
            .as_ref()
            .map_or_else(|| SecretString::from(""), |value| value.0.clone());
        env.push(ExecEnvVar {
            name: name.to_string(),
            value,
        });
    }
    let interactive_mode = match non_empty(&raw.interactive_mode) {
        None | Some("IfAvailable") => ExecInteractiveMode::IfAvailable,
        Some("Never") => ExecInteractiveMode::Never,
        Some("Always") => ExecInteractiveMode::Always,
        Some(_) => return Err(user.invalid(LIST, "user.exec.interactiveMode")),
    };
    Ok(ExecSpec {
        api_version,
        command,
        args,
        env,
        interactive_mode,
        provide_cluster_info: raw.provide_cluster_info.unwrap_or(false),
        install_hint: non_empty(&raw.install_hint).map(str::to_string),
    })
}
