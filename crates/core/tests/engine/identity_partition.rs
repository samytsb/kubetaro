//! Partition key, environment fingerprint and installation key: a renewed token or
//! certificate keeps its partition, the trust and the identity fields move it, and a
//! launch with another environment takes the "identité différente" path.

use std::path::{Path, PathBuf};

use kd_api::Code;
use kd_core::identity::{
    EnvFingerprint, EnvRecheck, IdentityError, InstallKey, PartitionKey, env_fingerprint,
    partition_after_env, partition_key, startup_partition_key,
};
use kd_core::live::{
    AuthSpec, BearerSource, CaBundle, ClientCertificateSource, ClusterTarget, ContextSpec,
    ExecEnvVar, ExecInteractiveMode, ExecSpec, HasCode, PemSource, ResolvedEnv, TlsVerification,
    TrustAnchors, UnsupportedAuth,
};
use secrecy::SecretString;

/// The witness planted in every secret value.
const WITNESS: &str = "kd-witness";

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/identity")
        .join(name)
}

fn read_fixture(name: &str) -> String {
    std::fs::read_to_string(fixture(name)).expect("fixture")
}

fn key() -> InstallKey {
    InstallKey::from_bytes([42; 32])
}

fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

fn context(auth: AuthSpec) -> ContextSpec {
    ContextSpec {
        context_name: "dev".to_string(),
        cluster_name: "dev".to_string(),
        user_name: "alice".to_string(),
        namespace: Some("payments".to_string()),
        target: ClusterTarget::new("https://k8s.test:6443"),
        auth,
        user_file: fixture("kubeconfig-not-read"),
        kubeconfig_files: vec![fixture("kubeconfig-not-read")],
    }
}

fn token(value: &str) -> AuthSpec {
    AuthSpec {
        bearer: Some(BearerSource::Inline(secret(value))),
        ..AuthSpec::anonymous()
    }
}

fn client_certificate(certificate: PemSource) -> AuthSpec {
    AuthSpec {
        client_certificate: Some(ClientCertificateSource {
            certificate,
            key: PemSource::Inline(secret("kd-witness-client-key")),
        }),
        ..AuthSpec::anonymous()
    }
}

fn aws_exec(env: Vec<ExecEnvVar>) -> AuthSpec {
    AuthSpec {
        exec: Some(ExecSpec {
            api_version: "client.authentication.k8s.io/v1beta1".to_string(),
            command: "aws".to_string(),
            args: [
                "--region",
                "eu-west-1",
                "eks",
                "get-token",
                "--cluster-name",
                "prod",
            ]
            .into_iter()
            .map(secret)
            .collect(),
            env,
            interactive_mode: ExecInteractiveMode::IfAvailable,
            provide_cluster_info: false,
            install_hint: None,
        }),
        ..AuthSpec::anonymous()
    }
}

fn env(pairs: &[(&str, &str)]) -> ResolvedEnv {
    ResolvedEnv::from_pairs(
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string())),
    )
}

fn key_of(context: &ContextSpec) -> PartitionKey {
    let fingerprint = env_fingerprint(&key(), &context.auth, &ResolvedEnv::empty());
    partition_key(&key(), context, &fingerprint).expect("partition key")
}

#[test]
fn a_renewed_token_keeps_its_partition() {
    let before = key_of(&context(token("kd-witness-token-before")));
    let after = key_of(&context(token("kd-witness-token-after")));
    assert_eq!(before, after);
    assert!(!before.0.contains(WITNESS));
    // A token file that rotates keeps it too (only "a token is present" counts).
    let file = AuthSpec {
        bearer: Some(BearerSource::File(fixture("token-not-read"))),
        ..AuthSpec::anonymous()
    };
    assert_eq!(key_of(&context(file)), before);
    // No token at all is another partition.
    assert_ne!(key_of(&context(AuthSpec::anonymous())), before);
}

#[test]
fn a_renewed_client_certificate_keeps_its_partition() {
    let first = key_of(&context(client_certificate(PemSource::File(fixture(
        "alice-1.pem",
    )))));
    let renewed = key_of(&context(client_certificate(PemSource::File(fixture(
        "alice-2.pem",
    )))));
    assert_eq!(
        first, renewed,
        "same subject and issuer, new key and serial"
    );
    let inline = key_of(&context(client_certificate(PemSource::Inline(secret(
        &read_fixture("alice-1.pem"),
    )))));
    assert_eq!(inline, first, "data and file give the same key");
    let bob = key_of(&context(client_certificate(PemSource::File(fixture(
        "bob.pem",
    )))));
    assert_ne!(bob, first);
}

#[test]
fn an_unreadable_certificate_is_a_coded_error() {
    let missing = context(client_certificate(PemSource::File(fixture("missing.pem"))));
    let fingerprint = EnvFingerprint("e".to_string());
    let error = partition_key(&key(), &missing, &fingerprint).expect_err("missing file");
    assert_eq!(error, IdentityError::Certificate);
    assert_eq!(error.code(), Code::AuthCredentialsUnreadable);
    let garbage = context(client_certificate(PemSource::Inline(secret(
        "kd-witness not a certificate",
    ))));
    let error = partition_key(&key(), &garbage, &fingerprint).expect_err("garbage");
    assert!(!format!("{error:?} {error}").contains(WITNESS));
}

/// The context list reads the client certificate file of a context opened before (for
/// "last opened"): only a regular file is read. A device that blocks (`/dev/ptmx`) or
/// never ends (`/dev/zero`) and a FIFO without a writer are refused at once.
#[cfg(unix)]
#[test]
fn a_certificate_file_that_could_block_is_refused_at_once() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let fifo = dir.path().join("client.pem");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let mut paths = vec![fifo];
    paths.extend(
        ["/dev/zero", "/dev/ptmx"]
            .into_iter()
            .map(PathBuf::from)
            .filter(|device| device.exists()),
    );
    for path in paths {
        let (done, wait) = std::sync::mpsc::channel();
        let spec = context(client_certificate(PemSource::File(path.clone())));
        std::thread::spawn(move || {
            let fingerprint = EnvFingerprint("e".to_string());
            let _ = done.send(partition_key(&key(), &spec, &fingerprint).map(drop));
        });
        let read = wait
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("{} is read without waiting", path.display()));
        assert_eq!(read, Err(IdentityError::Certificate), "{}", path.display());
    }
}

#[test]
fn trust_and_server_move_the_partition() {
    let base = context(token("t"));
    let system = key_of(&base);

    let mut bundle_a = base.clone();
    bundle_a.target.trust = TrustAnchors::Bundle(CaBundle::from_pem(read_fixture("ca-a.pem")));
    let mut bundle_b = base.clone();
    bundle_b.target.trust = TrustAnchors::Bundle(CaBundle::from_pem(read_fixture("ca-b.pem")));
    let mut insecure = base.clone();
    insecure.target.tls_verification = TlsVerification::InsecureSkipVerify;
    let mut other_server = base.clone();
    other_server.target = ClusterTarget::new("https://k8s.test:7443");
    let mut other_user = base.clone();
    other_user.user_name = "bob".to_string();

    let keys = [
        system,
        key_of(&bundle_a),
        key_of(&bundle_b),
        key_of(&insecure),
        key_of(&other_server),
        key_of(&other_user),
    ];
    for (index, one) in keys.iter().enumerate() {
        for other in &keys[index + 1..] {
            assert_ne!(one, other);
        }
    }
    // The same CA read again gives the same key; a bundle without certificate fails.
    let mut again = base.clone();
    again.target.trust = TrustAnchors::Bundle(CaBundle::from_pem(read_fixture("ca-a.pem")));
    assert_eq!(key_of(&again), keys[1]);
    let mut broken = base;
    broken.target.trust = TrustAnchors::Bundle(CaBundle::from_pem("no certificate"));
    let fingerprint = EnvFingerprint("e".to_string());
    assert_eq!(
        partition_key(&key(), &broken, &fingerprint),
        Err(IdentityError::Certificate)
    );
}

#[test]
fn context_name_and_namespace_do_not_move_the_partition() {
    let base = context(token("t"));
    let mut renamed = base.clone();
    renamed.context_name = "prod-renamed".to_string();
    renamed.namespace = None;
    renamed.kubeconfig_files.push(fixture("other-not-read"));
    assert_eq!(key_of(&renamed), key_of(&base));
}

#[test]
fn exec_command_arguments_and_env_move_the_partition() {
    let plain = key_of(&context(aws_exec(Vec::new())));
    let mut other_args = aws_exec(Vec::new());
    if let Some(exec) = other_args.exec.as_mut() {
        exec.args
            .push(secret("--role-arn=arn:aws:iam::1:role/other"));
    }
    let mut other_command = aws_exec(Vec::new());
    if let Some(exec) = other_command.exec.as_mut() {
        exec.command = "/opt/homebrew/bin/aws".to_string();
    }
    let with_env = aws_exec(vec![ExecEnvVar {
        name: "AWS_PROFILE".to_string(),
        value: secret("prod"),
    }]);
    let keys = [
        plain,
        key_of(&context(other_args)),
        key_of(&context(other_command)),
        key_of(&context(with_env)),
    ];
    for (index, one) in keys.iter().enumerate() {
        for other in &keys[index + 1..] {
            assert_ne!(one, other);
        }
    }
}

#[test]
fn unsupported_methods_have_their_own_partition() {
    let oidc = AuthSpec {
        unsupported: Some(UnsupportedAuth::AuthProvider {
            name: "oidc".to_string(),
        }),
        ..AuthSpec::anonymous()
    };
    let basic = AuthSpec {
        unsupported: Some(UnsupportedAuth::BasicAuth),
        ..AuthSpec::anonymous()
    };
    let anonymous = key_of(&context(AuthSpec::anonymous()));
    assert_ne!(key_of(&context(oidc)), anonymous);
    assert_ne!(key_of(&context(basic)), anonymous);
}

#[test]
fn a_dock_launch_with_another_profile_takes_the_identity_differs_path() {
    let context = context(aws_exec(Vec::new()));
    // Previous session: the login shell exported AWS_PROFILE=prod.
    let previous = partition_after_env(
        &key(),
        &context,
        None,
        &env(&[("AWS_PROFILE", "prod"), ("PATH", "/usr/bin")]),
    )
    .expect("first session");
    assert_eq!(previous.recheck, EnvRecheck::FirstSession);
    let saved = previous.fingerprint.clone();

    // This session: the startup key comes from the saved fingerprint.
    let startup = startup_partition_key(&key(), &context, Some(&saved)).expect("startup key");
    assert_eq!(startup.as_ref(), Some(&previous.key));

    // Same identity variables (PATH changed, not an identity variable): unchanged.
    let same = partition_after_env(
        &key(),
        &context,
        Some(&saved),
        &env(&[
            ("AWS_PROFILE", "prod"),
            ("PATH", "/opt/homebrew/bin:/usr/bin"),
        ]),
    )
    .expect("same env");
    assert_eq!(same.recheck, EnvRecheck::Unchanged);
    assert_eq!(same.key, previous.key);

    // Launched from the Dock with another profile: the identity differs.
    let differs = partition_after_env(
        &key(),
        &context,
        Some(&saved),
        &env(&[("AWS_PROFILE", "dev")]),
    )
    .expect("other env");
    assert_eq!(
        differs.recheck,
        EnvRecheck::Differs {
            startup: previous.key.clone()
        }
    );
    assert_ne!(differs.key, previous.key);
    assert_ne!(differs.fingerprint, saved);
}

#[test]
fn the_first_session_has_no_startup_key() {
    let context = context(aws_exec(Vec::new()));
    assert_eq!(startup_partition_key(&key(), &context, None), Ok(None));
}

#[test]
fn every_identity_variable_counts_for_exec() {
    let auth = aws_exec(vec![ExecEnvVar {
        name: "KD_EXTRA".to_string(),
        value: secret("pinned"),
    }]);
    let base = env_fingerprint(&key(), &auth, &ResolvedEnv::empty());
    for name in [
        "AWS_PROFILE",
        "AWS_REGION",
        "CLOUDSDK_ACTIVE_CONFIG_NAME",
        "AZURE_CONFIG_DIR",
    ] {
        let changed = env_fingerprint(&key(), &auth, &env(&[(name, "x")]));
        assert_ne!(changed, base, "{name}");
    }
    // A variable the plugin does not read, or one pinned by the kubeconfig, does not.
    assert_eq!(
        env_fingerprint(
            &key(),
            &auth,
            &env(&[("HOME", "/Users/other"), ("KD_EXTRA", "x")])
        ),
        base
    );
}

#[test]
fn the_install_key_is_created_once_with_mode_0600() {
    let folder = tempfile::tempdir().expect("tempdir");
    let path = folder.path().join("app-data/install.key");
    let created = InstallKey::load_or_create(&path).expect("created");
    let loaded = InstallKey::load_or_create(&path).expect("loaded");
    let context = context(token("t"));
    let fingerprint = EnvFingerprint("e".to_string());
    assert_eq!(
        partition_key(&created, &context, &fingerprint),
        partition_key(&loaded, &context, &fingerprint)
    );
    assert_eq!(std::fs::read(&path).expect("key file").len(), 32);
    assert_only_key_file(path.parent().expect("parent"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        // A key file left readable by others is tightened on load.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        InstallKey::load_or_create(&path).expect("loaded");
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(format!("{created:?}"), "InstallKey(<redacted>)");
}

#[test]
fn a_damaged_install_key_is_never_replaced() {
    let folder = tempfile::tempdir().expect("tempdir");
    let path = folder.path().join("install.key");
    std::fs::write(&path, b"short").expect("write");
    let error = InstallKey::load_or_create(&path).expect_err("wrong length");
    assert_eq!(error, IdentityError::KeyFile { path: path.clone() });
    assert_eq!(error.code(), Code::StoreIo);
    assert_eq!(std::fs::read(&path).expect("kept"), b"short");
}

/// The folder holds the key file only (no temporary file left).
fn assert_only_key_file(folder: &Path) {
    let names: Vec<String> = std::fs::read_dir(folder)
        .expect("read_dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, ["install.key"]);
}
