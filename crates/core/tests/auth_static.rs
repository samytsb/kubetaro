//! Credential sources without a plugin: inline token, token file, client certificate
//! and key, unsupported methods.

#![cfg(unix)]

mod auth_support;

use std::sync::Arc;
use std::time::Duration;

use auth_support::*;
use kd_api::Code;
use kd_core::auth::{credential_source, read_static_credentials};
use kd_core::live::{
    AuthError, AuthProgress, AuthSpec, BearerSource, ClientCertificateSource, ContextSpec,
    CredentialSource, HasCode, PemSource, RefreshReason, UnsupportedAuth,
};
use secrecy::{ExposeSecret, SecretString};

const CERTIFICATE: &str =
    "-----BEGIN CERTIFICATE-----\nd2l0bmVzcy1jZXJ0\n-----END CERTIFICATE-----\n";
const KEY: &str =
    "-----BEGIN EC PRIVATE KEY-----\nd2l0bmVzcy1rZXk=\n-----END EC PRIVATE KEY-----\n";

fn context(dir: &FakeDir, auth: AuthSpec) -> ContextSpec {
    let mut context = exec_context(dir, exec_spec(std::path::Path::new("/unused"), &[]));
    context.auth = auth;
    context
}

fn build(dir: &FakeDir, auth: AuthSpec) -> Result<Arc<dyn CredentialSource>, AuthError> {
    credential_source(
        &context(dir, auth),
        options(Duration::from_secs(5), Duration::from_secs(5)),
    )
}

fn token_of(credentials: &kd_core::live::Credentials) -> Option<String> {
    credentials
        .bearer
        .as_ref()
        .map(|token| token.expose_secret().to_string())
}

#[tokio::test]
async fn anonymous_and_inline_token() {
    let dir = FakeDir::new();
    let anonymous = build(&dir, AuthSpec::anonymous()).expect("source");
    let credentials = anonymous.current().await.expect("anonymous");
    assert!(credentials.bearer.is_none() && credentials.client_identity.is_none());

    let inline = build(
        &dir,
        AuthSpec {
            bearer: Some(BearerSource::Inline(SecretString::from("witness-inline"))),
            ..AuthSpec::anonymous()
        },
    )
    .expect("source");
    let credentials = inline.current().await.expect("token");
    assert_eq!(token_of(&credentials).as_deref(), Some("witness-inline"));
    assert_eq!(credentials.expires_at, None);
    let refreshed = inline
        .refresh(RefreshReason::Unauthorized)
        .await
        .expect("token");
    assert_eq!(refreshed.serial, credentials.serial);
}

#[tokio::test]
async fn token_file_is_read_lazily_and_again_on_refresh() {
    let dir = FakeDir::new();
    let path = dir.path("token");
    let source = build(
        &dir,
        AuthSpec {
            bearer: Some(BearerSource::File(path.clone())),
            ..AuthSpec::anonymous()
        },
    )
    .expect("building reads nothing");
    let error = source.current().await.expect_err("missing file");
    assert_eq!(
        error,
        AuthError::CredentialsUnreadable {
            path: Some(path.clone())
        }
    );
    assert_eq!(error.code(), Code::AuthCredentialsUnreadable);
    // No plugin, no stderr.
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthCredentialsUnreadable,
            params: error.params(),
            stderr_tail: Vec::new(),
        }
    );

    std::fs::write(&path, "token-one\n").expect("write");
    assert!(source.current().await.is_err(), "the failure is latched");
    assert!(source.refresh(RefreshReason::Unauthorized).await.is_err());
    let first = source
        .refresh(RefreshReason::UserRetry)
        .await
        .expect("token");
    assert_eq!(token_of(&first).as_deref(), Some("token-one"));
    assert_eq!(first.serial, 1);

    // Same content: same serial. Rotated content: new serial.
    let same = source
        .refresh(RefreshReason::Unauthorized)
        .await
        .expect("token");
    assert_eq!(same.serial, 1);
    std::fs::write(&path, "token-two").expect("write");
    assert_eq!(source.current().await.expect("cached").serial, 1);
    let rotated = source
        .refresh(RefreshReason::Unauthorized)
        .await
        .expect("token");
    assert_eq!(token_of(&rotated).as_deref(), Some("token-two"));
    assert_eq!(rotated.serial, 2);

    std::fs::write(&path, "  \n").expect("write");
    assert!(matches!(
        source.refresh(RefreshReason::Expiring).await,
        Err(AuthError::CredentialsUnreadable { .. })
    ));
}

#[tokio::test]
async fn client_certificate_from_files_and_inline() {
    let dir = FakeDir::new();
    let certificate = dir.file("client.crt", CERTIFICATE);
    let key = dir.file("client.key", KEY);
    let source = build(
        &dir,
        AuthSpec {
            client_certificate: Some(ClientCertificateSource {
                certificate: PemSource::File(certificate),
                key: PemSource::File(key.clone()),
            }),
            bearer: Some(BearerSource::Inline(SecretString::from("token-too"))),
            ..AuthSpec::anonymous()
        },
    )
    .expect("source");
    let credentials = source.current().await.expect("identity");
    let identity = credentials.client_identity.as_ref().expect("identity");
    assert_eq!(identity.certificate_pem.expose_secret(), CERTIFICATE);
    assert_eq!(identity.key_pem.expose_secret(), KEY);
    assert_eq!(token_of(&credentials).as_deref(), Some("token-too"));
    assert!(!format!("{credentials:?}").contains("witness"));

    std::fs::write(&key, "not a key").expect("write");
    assert!(matches!(
        source.refresh(RefreshReason::Unauthorized).await,
        Err(AuthError::CredentialsUnreadable { .. })
    ));

    let inline = AuthSpec {
        client_certificate: Some(ClientCertificateSource {
            certificate: PemSource::Inline(SecretString::from(CERTIFICATE)),
            key: PemSource::Inline(SecretString::from(KEY)),
        }),
        ..AuthSpec::anonymous()
    };
    let credentials = read_static_credentials(&inline).expect("inline identity");
    assert!(credentials.client_identity.is_some());
    assert_eq!(credentials.serial, 1);

    let broken = AuthSpec {
        client_certificate: Some(ClientCertificateSource {
            certificate: PemSource::Inline(SecretString::from("witness")),
            key: PemSource::Inline(SecretString::from(KEY)),
        }),
        ..AuthSpec::anonymous()
    };
    let error = build(&dir, broken)
        .err()
        .expect("invalid inline certificate");
    assert_eq!(error, AuthError::CredentialsUnreadable { path: None });
}

/// A credentials file that is a pipe nobody writes to is refused at once: reading it would
/// hold the connection for ever.
#[test]
fn a_credentials_file_that_is_a_pipe_is_refused_without_waiting() {
    let dir = FakeDir::new();
    let pipe = dir.path("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let token = AuthSpec {
        bearer: Some(BearerSource::File(pipe.clone())),
        ..AuthSpec::anonymous()
    };
    let key = AuthSpec {
        client_certificate: Some(ClientCertificateSource {
            certificate: PemSource::Inline(SecretString::from(CERTIFICATE)),
            key: PemSource::File(pipe.clone()),
        }),
        ..AuthSpec::anonymous()
    };
    for auth in [token, key] {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(read_static_credentials(&auth).map(drop));
        });
        let read = wait
            .recv_timeout(Duration::from_secs(5))
            .expect("it answers without a writer");
        assert_eq!(
            read,
            Err(AuthError::CredentialsUnreadable {
                path: Some(pipe.clone())
            })
        );
    }
}

#[test]
fn unsupported_methods_fail_at_once() {
    let dir = FakeDir::new();
    let oidc = AuthSpec {
        unsupported: Some(UnsupportedAuth::AuthProvider {
            name: "oidc".to_string(),
        }),
        ..AuthSpec::anonymous()
    };
    let error = build(&dir, oidc).err().expect("oidc");
    assert_eq!(error.code(), Code::AuthOidcUnsupported);
    let basic = AuthSpec {
        unsupported: Some(UnsupportedAuth::BasicAuth),
        ..AuthSpec::anonymous()
    };
    let error = build(&dir, basic.clone()).err().expect("basic");
    assert_eq!(error.code(), Code::AuthProviderUnsupported);
    assert_eq!(
        read_static_credentials(&basic).err(),
        Some(AuthError::Unsupported {
            name: "basic-auth".to_string()
        })
    );
}
