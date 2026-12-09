//! The `ExecCredential` protocol of `client.authentication.k8s.io` (`v1` and `v1beta1`):
//! the `KUBERNETES_EXEC_INFO` input given to the plugin and the output it prints.

use kd_api::UnixMillis;
use secrecy::SecretString;
use serde::Deserialize;

use crate::live::{
    AuthError, ClientIdentity, ClusterTarget, Credentials, ExecSpec, TlsVerification, TrustAnchors,
};

/// The `apiVersion` values the app speaks (`v1alpha1` was removed from Kubernetes).
pub(super) const SUPPORTED_API_VERSIONS: [&str; 2] = [
    "client.authentication.k8s.io/v1",
    "client.authentication.k8s.io/v1beta1",
];

/// The `KUBERNETES_EXEC_INFO` value: the `ExecCredential` input, with the cluster when
/// `provideClusterInfo` is set. `interactive` is always false: stdin is closed.
pub(super) fn exec_info_json(spec: &ExecSpec, target: &ClusterTarget) -> String {
    let mut spec_value = serde_json::json!({ "interactive": false });
    if spec.provide_cluster_info {
        let mut cluster = serde_json::json!({ "server": target.server });
        if let Some(name) = &target.tls_server_name {
            cluster["tls-server-name"] = serde_json::Value::from(name.as_str());
        }
        if target.tls_verification == TlsVerification::InsecureSkipVerify {
            cluster["insecure-skip-tls-verify"] = serde_json::Value::from(true);
        }
        if let TrustAnchors::Bundle(bundle) = &target.trust {
            cluster["certificate-authority-data"] =
                serde_json::Value::from(base64_encode(bundle.pem()));
        }
        if let Some(proxy) = &target.proxy_url {
            cluster["proxy-url"] = serde_json::Value::from(proxy.expose_url());
        }
        spec_value["cluster"] = cluster;
    }
    serde_json::json!({
        "apiVersion": spec.api_version,
        "kind": "ExecCredential",
        "spec": spec_value,
    })
    .to_string()
}

/// The output of a plugin, as printed on stdout.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExecCredentialOutput {
    api_version: Option<String>,
    kind: Option<String>,
    status: Option<ExecCredentialStatus>,
}

/// `status` of the output. The strings are moved into secrets right after parsing.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExecCredentialStatus {
    token: Option<String>,
    client_certificate_data: Option<String>,
    client_key_data: Option<String>,
    expiration_timestamp: Option<String>,
}

/// Parses the stdout of the plugin `plugin` into credentials (serial 0; the source
/// numbers them), like client-go: same `apiVersion` as asked, kind `ExecCredential`, a
/// token or a certificate and key pair, an optional RFC 3339 expiry that is not past
/// at `now`.
pub(super) fn parse_exec_credential(
    stdout: &[u8],
    spec: &ExecSpec,
    plugin: &str,
    now: UnixMillis,
) -> Result<Credentials, AuthError> {
    let invalid = || AuthError::PluginInvalidOutput {
        plugin: plugin.to_string(),
    };
    let output: ExecCredentialOutput = serde_json::from_slice(stdout).map_err(|_| invalid())?;
    if output.api_version.as_deref() != Some(spec.api_version.as_str())
        || output.kind.as_deref() != Some("ExecCredential")
    {
        return Err(invalid());
    }
    let status = output.status.ok_or_else(invalid)?;
    let bearer = status
        .token
        .filter(|token| !token.is_empty())
        .map(SecretString::from);
    let certificate = status
        .client_certificate_data
        .filter(|data| !data.is_empty())
        .map(SecretString::from);
    let key = status
        .client_key_data
        .filter(|data| !data.is_empty())
        .map(SecretString::from);
    let client_identity = match (certificate, key) {
        (Some(certificate_pem), Some(key_pem)) => {
            super::file_source::check_identity(&certificate_pem, &key_pem)
                .map_err(|()| invalid())?;
            Some(ClientIdentity {
                certificate_pem,
                key_pem,
            })
        }
        (None, None) => None,
        _ => return Err(invalid()),
    };
    if bearer.is_none() && client_identity.is_none() {
        return Err(invalid());
    }
    let expires_at = match status.expiration_timestamp {
        Some(text) => Some(
            text.parse::<jiff::Timestamp>()
                .map_err(|_| invalid())?
                .as_millisecond(),
        ),
        None => None,
    };
    if expires_at.is_some_and(|expires_at| expires_at <= now) {
        return Err(AuthError::CredentialsExpired {
            plugin: Some(plugin.to_string()),
        });
    }
    Ok(Credentials {
        bearer,
        client_identity,
        expires_at,
        serial: 0,
    })
}

/// Standard base64 with padding (`certificate-authority-data`).
pub(super) fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;
    use crate::live::{CaBundle, ExecInteractiveMode, ProxyUrl};

    fn spec(api_version: &str, provide_cluster_info: bool) -> ExecSpec {
        ExecSpec {
            api_version: api_version.to_string(),
            command: "plugin".to_string(),
            args: Vec::new(),
            env: Vec::new(),
            interactive_mode: ExecInteractiveMode::Never,
            provide_cluster_info,
            install_hint: None,
        }
    }

    #[test]
    fn base64_matches_the_rfc_vectors() {
        let vectors = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (input, expected) in vectors {
            assert_eq!(base64_encode(input.as_bytes()), expected);
        }
    }

    #[test]
    fn exec_info_carries_the_cluster_only_when_asked() {
        let mut target = ClusterTarget::new("https://k8s.test:6443");
        target.trust = TrustAnchors::Bundle(CaBundle::from_pem("foo"));
        target.tls_server_name = Some("api.k8s.test".to_string());
        target.proxy_url = Some(ProxyUrl::new("http://proxy.test:3128".to_string()));
        let without: serde_json::Value = serde_json::from_str(&exec_info_json(
            &spec("client.authentication.k8s.io/v1", false),
            &target,
        ))
        .expect("json");
        assert_eq!(without["kind"], "ExecCredential");
        assert_eq!(without["spec"]["interactive"], false);
        assert!(without["spec"].get("cluster").is_none());
        let with: serde_json::Value = serde_json::from_str(&exec_info_json(
            &spec("client.authentication.k8s.io/v1beta1", true),
            &target,
        ))
        .expect("json");
        assert_eq!(with["apiVersion"], "client.authentication.k8s.io/v1beta1");
        let cluster = &with["spec"]["cluster"];
        assert_eq!(cluster["server"], "https://k8s.test:6443");
        assert_eq!(cluster["tls-server-name"], "api.k8s.test");
        assert_eq!(cluster["certificate-authority-data"], "Zm9v");
        assert_eq!(cluster["proxy-url"], "http://proxy.test:3128");
    }

    #[test]
    fn output_is_checked_like_client_go() {
        let spec = spec("client.authentication.k8s.io/v1", false);
        let ok = br#"{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential",
            "status":{"token":"witness","expirationTimestamp":"2030-01-01T00:00:00Z"}}"#;
        let credentials = parse_exec_credential(ok, &spec, "p", 0).expect("valid");
        assert_eq!(
            credentials.bearer.as_ref().map(|t| t.expose_secret()),
            Some("witness")
        );
        assert_eq!(credentials.expires_at, Some(1_893_456_000_000));
        let invalid = |body: &[u8]| parse_exec_credential(body, &spec, "p", 0).err();
        let expected = Some(AuthError::PluginInvalidOutput {
            plugin: "p".to_string(),
        });
        assert_eq!(invalid(b"not json"), expected);
        assert_eq!(
            invalid(br#"{"apiVersion":"client.authentication.k8s.io/v1beta1","kind":"ExecCredential","status":{"token":"t"}}"#),
            expected
        );
        assert_eq!(
            invalid(br#"{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential"}"#),
            expected
        );
        assert_eq!(
            invalid(br#"{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential","status":{"clientCertificateData":"x"}}"#),
            expected
        );
        assert_eq!(
            invalid(br#"{"apiVersion":"client.authentication.k8s.io/v1","kind":"ExecCredential","status":{"token":"t","expirationTimestamp":"soon"}}"#),
            expected
        );
        let past = parse_exec_credential(ok, &spec, "p", 1_893_456_000_000).err();
        assert_eq!(
            past,
            Some(AuthError::CredentialsExpired {
                plugin: Some("p".to_string())
            })
        );
    }
}
