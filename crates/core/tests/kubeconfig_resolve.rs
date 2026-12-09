//! Resolving a context of the fixture kubeconfigs into a `ContextSpec`: relative paths,
//! data against file fields, exec plugins, unsupported methods, proxies, TLS, and the
//! errors. Only fixture files and temp dirs: never a real kubeconfig.

use std::path::PathBuf;

use kd_api::Code;
use kd_api::codes::param;
use kd_core::kubeconfig::{AuthSummary, Kubeconfig, KubeconfigError, KubeconfigSources};
use kd_core::live::{
    AuthMethod, BearerSource, ContextSpec, ExecInteractiveMode, HasCode, PemSource,
    TlsVerification, TrustAnchors, UnsupportedAuth,
};
use secrecy::ExposeSecret;

fn fixture(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/kubeconfig")
        .join(relative)
}

fn load(files: &[PathBuf]) -> Kubeconfig {
    Kubeconfig::load(&KubeconfigSources::from_files(files.to_vec())).expect("fixture loads")
}

fn load_fixture(name: &str) -> Kubeconfig {
    load(&[fixture(name)])
}

/// Writes `text` as a kubeconfig in a new temp dir.
fn temp_kubeconfig(text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("config");
    std::fs::write(&file, text).expect("write");
    (dir, file)
}

/// Asserts that no secret marker of the fixtures reaches a `Debug` output.
fn assert_no_witness(debug: &str) {
    assert!(!debug.contains("kd-witness"), "{debug}");
    // base64 of `kd-witness`, and the client-key-data value of data.yaml.
    assert!(!debug.contains("a2Qtd2l0bmVzcw"), "{debug}");
    assert!(!debug.contains("LS0tLS1CRUdJTiBQUklWQVRF"), "{debug}");
    assert!(!debug.contains("PRIVATE KEY"), "{debug}");
}

#[test]
fn context_and_user_from_two_files_with_relative_paths() {
    let files = [
        fixture("split/contexts.yaml"),
        fixture("split/creds/users.yaml"),
    ];
    let config = load(&files);
    let spec = config.resolve(None).expect("current context resolves");

    assert_eq!(spec.context_name, "payments");
    assert_eq!(spec.cluster_name, "payments-cluster");
    assert_eq!(spec.user_name, "payments-admin");
    assert_eq!(spec.namespace.as_deref(), Some("payments"));
    assert_eq!(spec.target.server, "https://k8s.test:6443");
    assert_eq!(spec.user_file, fixture("split/creds/users.yaml"));
    assert_eq!(spec.kubeconfig_files, files);

    // The CA path is relative to the cluster file and read into the bundle.
    let TrustAnchors::Bundle(bundle) = &spec.target.trust else {
        panic!("expected a CA bundle");
    };
    let expected = std::fs::read(fixture("split/certs/ca.pem")).expect("ca fixture");
    assert_eq!(bundle.pem(), expected.as_slice());
    assert_eq!(bundle.certificates().map(|c| c.len()), Ok(1));

    // Certificate paths are relative to the user file and stay paths.
    let certificate = spec.auth.client_certificate.as_ref().expect("client cert");
    let PemSource::File(cert_path) = &certificate.certificate else {
        panic!("expected a certificate path");
    };
    let PemSource::File(key_path) = &certificate.key else {
        panic!("expected a key path");
    };
    assert_eq!(cert_path, &fixture("split/creds/certs/client.crt"));
    assert_eq!(key_path, &fixture("split/creds/certs/client.key"));
    assert_eq!(spec.auth.method(), AuthMethod::ClientCertificate);
}

#[test]
fn the_context_flag_wins_over_current_context() {
    let config = load(&[
        fixture("split/contexts.yaml"),
        fixture("split/creds/users.yaml"),
    ]);
    let spec = config.resolve(Some("staging")).expect("staging resolves");
    assert_eq!(spec.user_name, "staging-user");
    assert_eq!(spec.namespace, None);
    let Some(BearerSource::File(token_file)) = &spec.auth.bearer else {
        panic!("expected a token file");
    };
    // `../tokens/staging-token` against split/creds/: a path, not normalized, not read.
    assert_eq!(token_file, &fixture("split/creds/../tokens/staging-token"));
    assert!(token_file.exists());
    assert_eq!(spec.auth.method(), AuthMethod::TokenFile);

    // An empty --context counts as absent.
    let current = config.resolve(Some("")).expect("current context");
    assert_eq!(current.context_name, "payments");
}

#[test]
fn data_fields_win_over_file_fields_and_token_over_token_file() {
    let config = load_fixture("data.yaml");

    let data = config.resolve(Some("data")).expect("data resolves");
    let TrustAnchors::Bundle(bundle) = &data.target.trust else {
        panic!("expected a CA bundle from the data field");
    };
    assert!(bundle.pem().starts_with(b"-----BEGIN CERTIFICATE-----"));
    let certificate = data.auth.client_certificate.as_ref().expect("client cert");
    let PemSource::Inline(key) = &certificate.key else {
        panic!("expected inline key data");
    };
    assert!(key.expose_secret().contains("kd-witness-key-data"));
    let PemSource::Inline(cert) = &certificate.certificate else {
        panic!("expected inline certificate data");
    };
    assert!(
        cert.expose_secret()
            .starts_with("-----BEGIN CERTIFICATE-----")
    );
    assert_no_witness(&format!("{data:?}"));

    let token = config.resolve(Some("token")).expect("token resolves");
    assert_eq!(token.target.trust, TrustAnchors::System);
    let Some(BearerSource::Inline(value)) = &token.auth.bearer else {
        panic!("expected the inline token");
    };
    assert_eq!(value.expose_secret(), "kd-witness-token");
    assert_eq!(token.auth.method(), AuthMethod::Token);
    assert_no_witness(&format!("{token:?}"));

    let file = config.resolve(Some("token-file")).expect("token file");
    let Some(BearerSource::File(path)) = &file.auth.bearer else {
        panic!("expected a token file");
    };
    assert_eq!(path, &fixture("split/tokens/staging-token"));

    let anonymous = config.resolve(Some("anonymous")).expect("anonymous");
    assert_eq!(anonymous.auth.method(), AuthMethod::Anonymous);
}

#[test]
fn exec_plugins_resolve_their_command_and_keep_secrets() {
    let config = load_fixture("exec.yaml");

    let relative = config.resolve(None).expect("relative plugin");
    let exec = relative.auth.exec.as_ref().expect("exec");
    assert_eq!(
        exec.command,
        fixture("bin/fake-plugin").display().to_string()
    );
    assert_eq!(exec.plugin_name(), "fake-plugin");
    assert_eq!(exec.api_version, "client.authentication.k8s.io/v1");
    let args: Vec<&str> = exec.args.iter().map(|a| a.expose_secret()).collect();
    assert_eq!(args, ["--secret", "kd-witness-arg"]);
    assert_eq!(exec.env.len(), 1);
    assert_eq!(exec.env[0].name, "FAKE_SECRET");
    assert_eq!(exec.env[0].value.expose_secret(), "kd-witness-env");
    assert_eq!(exec.interactive_mode, ExecInteractiveMode::Never);
    assert!(exec.provide_cluster_info);
    assert_eq!(
        exec.install_hint.as_deref(),
        Some("Install the fake plugin.")
    );
    // exec wins over the kubeconfig token, which is dropped.
    assert!(relative.auth.bearer.is_none());
    assert_eq!(relative.auth.method(), AuthMethod::Exec);
    assert_no_witness(&format!("{relative:?} {config:?}"));

    let bare = config.resolve(Some("bare-plugin")).expect("bare plugin");
    let exec = bare.auth.exec.as_ref().expect("exec");
    assert_eq!(exec.command, "aws");
    assert_eq!(exec.interactive_mode, ExecInteractiveMode::IfAvailable);
    assert!(exec.env.is_empty());
    assert!(!exec.provide_cluster_info);

    let tty = config.resolve(Some("always-tty")).expect("always");
    let exec = tty.auth.exec.as_ref().expect("exec");
    assert_eq!(exec.command, "/opt/fake/bin/login-plugin");
    assert_eq!(exec.interactive_mode, ExecInteractiveMode::Always);

    let summary = config.auth_summary(Some("bare-plugin")).expect("summary");
    assert_eq!(summary.label(), "exec: aws");
}

#[test]
fn unsupported_methods_are_flagged_and_oidc_points_to_kubelogin() {
    let config = load_fixture("unsupported.yaml");
    let unsupported = |context: &str| -> UnsupportedAuth {
        let spec: ContextSpec = config.resolve(Some(context)).expect(context);
        assert_eq!(spec.auth.method(), AuthMethod::Unsupported, "{context}");
        assert_no_witness(&format!("{spec:?}"));
        spec.auth.unsupported.expect("unsupported")
    };

    let oidc = unsupported("oidc");
    assert_eq!(oidc.code(), Code::AuthOidcUnsupported);
    assert_eq!(
        oidc.params().get(param::NAME).map(String::as_str),
        Some("oidc")
    );
    let gcp = unsupported("gcp");
    assert_eq!(gcp.code(), Code::AuthProviderUnsupported);
    assert_eq!(unsupported("basic"), UnsupportedAuth::BasicAuth);
    assert_eq!(unsupported("impersonate"), UnsupportedAuth::Impersonation);

    let labels: Vec<String> = ["oidc", "basic"]
        .iter()
        .map(|context| {
            config
                .auth_summary(Some(context))
                .map(|summary| summary.label())
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(labels, ["oidc (unsupported)", "basic auth (unsupported)"]);
    assert_no_witness(&format!("{config:?}"));
}

#[test]
fn proxy_url_tls_server_name_and_insecure_are_kept() {
    let config = load_fixture("proxy.yaml");

    let proxied = config.resolve(None).expect("behind proxy");
    assert_eq!(
        proxied.target.server,
        "https://10.0.0.1:6443/k8s/clusters/c-abc"
    );
    assert_eq!(proxied.target.server_for_display(), "https://10.0.0.1:6443");
    let proxy = proxied.target.proxy_url.as_ref().expect("proxy url");
    assert_eq!(
        proxy.expose_url(),
        "http://proxy-user:kd-witness-proxy@proxy.test:3128"
    );
    assert_eq!(
        proxied.target.tls_server_name.as_deref(),
        Some("api.internal.test")
    );
    assert!(!proxied.target.is_insecure());
    assert_no_witness(&format!("{proxied:?}"));

    let insecure = config.resolve(Some("insecure")).expect("insecure");
    assert!(insecure.target.is_insecure());
    assert_eq!(
        insecure.target.tls_verification,
        TlsVerification::InsecureSkipVerify
    );
    assert_eq!(insecure.target.trust, TrustAnchors::System);
}

#[test]
fn unknown_fields_are_ignored() {
    let config = load_fixture("unknown-fields.yaml");
    let spec = config.resolve(None).expect("tolerant resolves");
    assert_eq!(spec.target.server, "https://k8s.test:6443");
    assert_eq!(spec.auth.method(), AuthMethod::Token);
    assert_eq!(
        AuthSummary::of(&spec.auth),
        AuthSummary {
            method: AuthMethod::Token,
            plugin: None,
            unsupported: None
        }
    );
}

#[test]
fn missing_context_cluster_or_user_is_context_not_found() {
    let (_dir, file) = temp_kubeconfig(
        "clusters:\n- name: c\n  cluster: {server: https://k8s.test:6443}\nusers:\n- name: u\n  user: {}\ncontexts:\n- name: no-user\n  context: {cluster: c, user: ghost}\n- name: no-cluster\n  context: {cluster: ghost, user: u}\n- name: unnamed\n  context: {cluster: c}\n",
    );
    let config = load(std::slice::from_ref(&file));
    for context in ["no-user", "no-cluster", "unnamed", "absent"] {
        let error = config.resolve(Some(context)).expect_err(context);
        assert_eq!(
            error,
            KubeconfigError::ContextNotFound {
                context: context.to_string()
            }
        );
        assert_eq!(error.code(), Code::AuthContextNotFound);
        assert_eq!(
            error.params().get(param::CONTEXT).map(String::as_str),
            Some(context)
        );
    }
    let error = config.resolve(None).expect_err("no current context");
    assert_eq!(error, KubeconfigError::NoContext { path: Some(file) });
    assert_eq!(error.code(), Code::AuthNoContext);
}

#[test]
fn invalid_servers_are_refused_without_quoting_them() {
    for server in [
        "https://admin:kd-witness-password@k8s.test:6443",
        "ftp://k8s.test",
        "k8s.test:6443",
        "https://k8s.test:6443/?kd-witness=1",
        "",
    ] {
        let text = format!(
            "clusters:\n- name: c\n  cluster: {{server: \"{server}\"}}\nusers:\n- name: u\n  user: {{}}\ncontexts:\n- name: ctx\n  context: {{cluster: c, user: u}}\n"
        );
        let (_dir, file) = temp_kubeconfig(&text);
        let config = load(std::slice::from_ref(&file));
        let error = config.resolve(Some("ctx")).expect_err(server);
        assert_eq!(
            error,
            KubeconfigError::InvalidServer {
                context: "ctx".to_string(),
                path: file.clone()
            },
            "{server}"
        );
        assert_eq!(error.code(), Code::AuthKubeconfigInvalid);
        // The picker never shows user information either.
        assert_no_witness(&format!(
            "{error} {error:?} {:?} {config:?}",
            error.params()
        ));
    }

    let (_dir, file) = temp_kubeconfig(
        "clusters:\n- name: c\n  cluster: {server: \"https://admin:kd-witness@k8s.test:6443/x\"}\ncontexts:\n- name: ctx\n  context: {cluster: c, user: u}\n",
    );
    let config = load(&[file]);
    assert_eq!(
        config.contexts()[0].server.as_deref(),
        Some("https://k8s.test:6443")
    );
}

#[test]
fn invalid_entries_give_their_location() {
    let cases = [
        (
            "certificate-authority-data: LS0tLS1CRUdJTiBDRVJUSUZJQ0FURS0tLS0tClptRnJaUzFqWVMxbWIzSXRkR1Z6ZEhNPQotLS0tLUVORCBDRVJUSUZJQ0FURS0tLS0tCg==\n    insecure-skip-tls-verify: true",
            "user: {}",
            "clusters[0].cluster.insecure-skip-tls-verify",
        ),
        (
            "certificate-authority-data: \"not base64!\"",
            "user: {}",
            "clusters[0].cluster.certificate-authority-data",
        ),
        (
            "certificate-authority-data: bm90IGEgcGVt",
            "user: {}",
            "clusters[0].cluster.certificate-authority-data",
        ),
        (
            "insecure-skip-tls-verify: false",
            "user: {client-certificate: c.crt}",
            "users[0].user.client-key",
        ),
        (
            "insecure-skip-tls-verify: false",
            "user: {client-certificate: c.crt, client-key-data: \"kd-witness not base64\"}",
            "users[0].user.client-key-data",
        ),
        (
            "insecure-skip-tls-verify: false",
            "user: {exec: {command: aws}}",
            "users[0].user.exec.apiVersion",
        ),
        (
            "insecure-skip-tls-verify: false",
            "user: {exec: {apiVersion: client.authentication.k8s.io/v1, command: aws, interactiveMode: Sometimes}}",
            "users[0].user.exec.interactiveMode",
        ),
        (
            "insecure-skip-tls-verify: false",
            "user: {exec: {apiVersion: client.authentication.k8s.io/v1, command: aws, env: [{value: kd-witness}]}}",
            "users[0].user.exec.env[0].name",
        ),
    ];
    for (cluster, user, location) in cases {
        let text = format!(
            "clusters:\n- name: c\n  cluster:\n    server: https://k8s.test:6443\n    {cluster}\nusers:\n- name: u\n  {user}\ncontexts:\n- name: ctx\n  context: {{cluster: c, user: u}}\n"
        );
        let (_dir, file) = temp_kubeconfig(&text);
        let error = load(std::slice::from_ref(&file))
            .resolve(Some("ctx"))
            .expect_err(location);
        assert_eq!(
            error,
            KubeconfigError::Invalid {
                path: file,
                location: Some(location.to_string())
            }
        );
        assert_eq!(
            error.params().get(param::JSON_PATH).map(String::as_str),
            Some(location)
        );
        assert_no_witness(&format!("{error} {error:?}"));
    }
}

#[test]
fn a_missing_ca_file_is_a_referenced_file_error() {
    let (dir, file) = temp_kubeconfig(
        "clusters:\n- name: c\n  cluster: {server: https://k8s.test:6443, certificate-authority: ca/missing.pem}\nusers:\n- name: u\n  user: {}\ncontexts:\n- name: ctx\n  context: {cluster: c, user: u}\n",
    );
    let error = load(&[file]).resolve(Some("ctx")).expect_err("missing CA");
    assert_eq!(
        error,
        KubeconfigError::ReferencedFileUnreadable {
            path: dir.path().join("ca/missing.pem")
        }
    );
    assert_eq!(error.code(), Code::AuthKubeconfigInvalid);
}

#[test]
fn base64_data_may_be_wrapped_over_lines() {
    let (_dir, file) = temp_kubeconfig(
        "clusters:\n- name: c\n  cluster:\n    server: https://k8s.test:6443\n    certificate-authority-data: |\n      LS0tLS1CRUdJTiBDRVJUSUZJQ0FURS0tLS0tClptRnJaUzFqWVMxbWIzSXRkR1Z6\n      ZEhNPQotLS0tLUVORCBDRVJUSUZJQ0FURS0tLS0tCg==\nusers:\n- name: u\n  user: {}\ncontexts:\n- name: ctx\n  context: {cluster: c, user: u}\n",
    );
    let spec = load(&[file]).resolve(Some("ctx")).expect("wrapped data");
    assert!(matches!(spec.target.trust, TrustAnchors::Bundle(_)));
}

#[test]
fn the_kubeconfig_is_never_written() {
    let files = [
        fixture("split/contexts.yaml"),
        fixture("split/creds/users.yaml"),
        fixture("data.yaml"),
    ];
    let before: Vec<Vec<u8>> = files
        .iter()
        .map(|file| std::fs::read(file).expect("read"))
        .collect();
    let config = load(&files);
    for context in config.contexts() {
        let _ = config.resolve(Some(&context.name));
    }
    let after: Vec<Vec<u8>> = files
        .iter()
        .map(|file| std::fs::read(file).expect("read"))
        .collect();
    assert_eq!(before, after);
}
