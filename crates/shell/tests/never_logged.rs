//! "Jamais journalisé" (a release-blocking test): logging runs at `trace`, witnesses of every
//! item of the canonical sensitive list are logged the ways the app could log them (through
//! the types that hold them, as raw text with a token shape, through the HTTP crates), then
//! every log file is scanned for each witness, plain and base64.
//!
//! This binary holds one test only: it installs the process-wide subscriber with
//! `logging::init`, like `main`.

use std::path::{Path, PathBuf};

use kd_api::debug_shell::DebugEnd;
use kd_api::detail::YamlText;
use kd_api::pod_shell::{ShellEnd, TerminalSize};
use kd_api::secret_values::{RevealedEncoding, RevealedValue, SecretValue};
use kd_api::{Event, Kind, ObjectKey};
use kd_core::debug_container::{self, DebugOrder, PodPlace};
use kd_core::exec_stream::fake::{FakeProgram, FromApp};
use kd_core::exec_stream::{ExecRequest, ExecStream, Input};
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::live::{
    AuthProgress, AuthSpec, BearerSource, ClientCertificateSource, ClientIdentity, Credentials,
    ExecEnvVar, ExecInteractiveMode, ExecSpec, PemSource, ProxyUrl, RawObject, parse_env_dump,
    write_env_dump,
};
use kd_shell::logging::{self, LogConfig, LogLevel};

const SECRET_VALUE: &str = "witness-secret-value-4c1d";
const BEARER_TOKEN: &str = "witness-bearer-token-9a7e";
const CLIENT_KEY: &str = "d2l0bmVzcy1jbGllbnQta2V5LWZmMDE";
const CLIENT_CERT: &str = "d2l0bmVzcy1jbGllbnQtY2VydC0zMjE";
const BASIC_PASSWORD: &str = "witness-basic-password-77b2";
const EXEC_ARG: &str = "witness-exec-arg-31f0";
const EXEC_ENV: &str = "witness-exec-env-5b2c";
const PLUGIN_STDERR: &str = "witness-plugin-stderr-e8d4";
const DUMP_VALUE: &str = "witness-login-env-dump-0a9b";
const LAST_APPLIED: &str = "witness-last-applied-6f3e";
const JWT: &str = "eyJhbGciOiJSUzI1NiJ9.eyJ3aXRuZXNzIjoiand0In0.d2l0bmVzcy1zaWduYXR1cmU";
const AWS_KEY_ID: &str = "AKIAWITNESS7EXAMPLE0";
const GOOGLE_TOKEN: &str = "ya29.witness-google-token-12ab";
const EKS_TOKEN: &str = "k8s-aws-v1.d2l0bmVzcy1la3MtdG9rZW4";
const HTTP_BODY: &str = "witness-http-body-d00d";
const OPENSHIFT_TOKEN: &str = "sha256~witness-openshift-token-7c1a";
const SHELL_TYPED: &str = "witness-shell-typed-2b8e";
const SHELL_SHOWN: &str = "witness-shell-shown-c07d";
const DEBUG_IMAGE: &str = "witness.example.com/witness-debug-image-5e0c";
const NODE_SAID: &str = "witness-node-message-71fa";
const FILE_NAME: &str = "witness-file-name-90ab";
const FILE_CONTENT: &str = "witness-file-content-d1e2";
const HELM_VALUE: &str = "witness-helm-value-58fe";
const HELM_SAID: &str = "witness-helm-said-3a10";

/// Allowed in the logs: names (context, namespace, object, user).
const CONTEXT_NAME: &str = "prod-eu-witness-context";
const MARKER_LINE: &str = "trace-level-marker-line";
const CAPPED_WARNING: &str = "capped-target-warning-kept";

/// A fresh folder for `name` under the cargo test temp folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("kd-shell-never-logged")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A shell in a container, for real but for the container: what is typed in it and what it
/// shows go through the WebSocket of the app. The crate of its frames writes them to `log`
/// at its lowest level, which nothing here listens to.
fn run_a_shell() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get("/api/v1/namespaces/payments/pods/api-0/exec"),
        FakeResponse::exec(FakeProgram::new(|mut container| async move {
            container.write(SHELL_SHOWN.as_bytes()).await;
            while let Some(sent) = container.next().await {
                if matches!(&sent, FromApp::Bytes(typed) if typed.ends_with(b"\r")) {
                    container.exit(0).await;
                    return;
                }
            }
        })),
    );
    let request = ExecRequest {
        namespace: "payments".to_string(),
        pod: "api-0".to_string(),
        container: "app".to_string(),
        program: "sh".to_string(),
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime")
        .block_on(async {
            let stream = ExecStream::open(&server, &request).await.expect("a shell");
            let (keys, mut typed) = tokio::sync::mpsc::unbounded_channel();
            keys.send(Input::Bytes(format!("{SHELL_TYPED}\r").into_bytes()))
                .expect("the shell runs");
            let mut shown = Vec::new();
            let end = stream
                .run(TerminalSize::default(), &mut typed, |bytes| {
                    shown.extend_from_slice(bytes);
                })
                .await;
            assert_eq!(end, Some(ShellEnd::Exited { code: 0 }));
            assert_eq!(shown, SHELL_SHOWN.as_bytes());
        });
}

/// A debug container that cannot start: the image the user typed and what the Node says of it.
fn start_a_debug_container() {
    let pod = "/api/v1/namespaces/payments/pods/api-0";
    let server = FakeApiServer::new();
    let waiting = serde_json::json!({
        "metadata": {"name": "api-0", "uid": "6f1c2d3e-0000-4000-8000-000000000001"},
        "status": {"phase": "Running", "ephemeralContainerStatuses": [{
            "name": "debugger-ab12c",
            "state": {"waiting": {"reason": "ErrImagePull", "message": NODE_SAID}},
        }]},
    });
    let waiting = FakeResponse::json(200, &waiting.to_string());
    let write = RouteMatch::new(http::Method::PATCH, &format!("{pod}/ephemeralcontainers"));
    server.on(write, waiting.clone());
    server.on(RouteMatch::get(pod), waiting);
    let order = DebugOrder {
        place: PodPlace {
            namespace: "payments".to_string(),
            pod: "api-0".to_string(),
        },
        uid: "6f1c2d3e-0000-4000-8000-000000000001".to_string(),
        name: "debugger-ab12c".to_string(),
        image: DEBUG_IMAGE.to_string(),
        target: None,
        restricted_user: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        debug_container::add(&server, &order).await.expect("added");
        let end = debug_container::wait(&server, &order).await;
        let end = end.expect_err("no image");
        assert!(matches!(&end, DebugEnd::Image { message, .. } if message == NODE_SAID));
        // The app logs its name alone.
        tracing::info!(end = end.name(), "debug container answered");
    });
}

/// A file of a container copied here: its path and what it holds go through the same
/// connection.
fn copy_a_file() {
    use kd_api::pod_files::CopyKind;
    use kd_core::pod_files::{Place, download};

    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get("/api/v1/namespaces/payments/pods/api-0/exec"),
        FakeResponse::exec(FakeProgram::new(|mut container| async move {
            let written = format!("{}\n{FILE_CONTENT}", FILE_CONTENT.len());
            container.write(written.as_bytes()).await;
            container.exit(0).await;
        })),
    );
    let place = Place {
        namespace: "payments".to_string(),
        pod: "api-0".to_string(),
        container: "app".to_string(),
    };
    let into = scratch("copies");
    std::fs::create_dir_all(&into).expect("a folder");
    let path = format!("/run/secrets/{FILE_NAME}");
    let told: kd_core::pod_files::Told =
        std::sync::Arc::new(|progress| tracing::trace!(?progress, "copied"));
    let done = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime")
        .block_on(download(
            &server,
            &place,
            &path,
            CopyKind::File,
            into.clone(),
            told,
        ));
    tracing::trace!(?done, "copy ended");
    let copied = std::fs::read(into.join(FILE_NAME)).expect("the copy");
    assert_eq!(copied, FILE_CONTENT.as_bytes());
    let folder = kd_api::pod_files::FolderView {
        pod: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
        container: "app".to_string(),
        path,
        state: kd_api::pod_files::FolderState::Reading,
    };
    tracing::trace!(?folder, "folder on screen");
}

/// The change of a Helm release, as it goes from the host to the page: the values it starts
/// from, what changes in them, and what `helm` said.
fn change_a_release() {
    use kd_api::edit::{EditChange, EditChangeKind};
    use kd_api::helm_change::{
        ChangeGoal, ChangeProblem, ChangeReview, ChangeStep, ChangeView, ChartSource, KeptChart,
        OperationState, ReleaseOperation, UpgradeBase,
    };

    let said = || RevealedValue::new(RevealedEncoding::Text, HELM_SAID.to_string().into());
    let release = kd_api::helm::release_key("payments", "ledger");
    let field = EditChange {
        path: "database.host".to_string(),
        kind: EditChangeKind::Changed,
        before: Some(HELM_VALUE.to_string()),
        after: Some(HELM_VALUE.to_string()),
        masked: false,
    };
    let review = ChangeReview {
        chart_before: Default::default(),
        chart_after: Default::default(),
        objects: Vec::new(),
        more_objects: 0,
        same_objects: 0,
        values: vec![field],
        more_values: 0,
        hooks: Vec::new(),
        flux: false,
    };
    let view = ChangeView {
        id: 1,
        release: release.clone(),
        from: 3,
        goal: ChangeGoal::Upgrade,
        base: Some(std::sync::Arc::new(UpgradeBase {
            chart: Default::default(),
            kept: KeptChart::Whole,
            values: RevealedValue::new(RevealedEncoding::Text, HELM_VALUE.to_string().into()),
        })),
        step: ChangeStep::Reviewed(std::sync::Arc::new(review)),
    };
    tracing::trace!(?view, "helm change reviewed");
    let operation = ReleaseOperation {
        id: 1,
        release: release.clone(),
        goal: ChangeGoal::Upgrade,
        from: 3,
        to: 4,
        started_at: 0,
        state: OperationState::Failed {
            problem: ChangeProblem::Said(Some(said())),
            reverted: false,
        },
    };
    tracing::trace!(?operation, "helm change ended");
    // The host, which no thread answers here: what it is given is not in its `Debug`.
    let host = kd_shell::release_changes::ReleaseChanges::default();
    host.edit(&release, 3);
    host.check(HELM_VALUE.to_string(), ChartSource::Kept);
    tracing::trace!(?host, "helm host");
}

/// Standard base64 (the scan also looks for the encoded forms).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let value = chunk.iter().enumerate().fold(0u32, |value, (index, byte)| {
            value | (u32::from(*byte) << (16 - 8 * index))
        });
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(char::from(
                    ALPHABET[((value >> (18 - 6 * index)) & 63) as usize],
                ));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn pem(label: &str, body: &str) -> String {
    format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----\n")
}

/// Logs every witness, at every level, the ways the app could.
fn log_everything() {
    // Through the types that hold secrets (their Debug hides the values).
    let credentials = Credentials {
        bearer: Some(BEARER_TOKEN.to_string().into()),
        client_identity: Some(ClientIdentity {
            certificate_pem: pem("CERTIFICATE", CLIENT_CERT).into(),
            key_pem: pem("PRIVATE KEY", CLIENT_KEY).into(),
        }),
        expires_at: None,
        serial: 1,
    };
    tracing::trace!(?credentials, "credentials obtained");
    let auth = AuthSpec {
        bearer: Some(BearerSource::Inline(BEARER_TOKEN.to_string().into())),
        client_certificate: Some(ClientCertificateSource {
            certificate: PemSource::Inline(pem("CERTIFICATE", CLIENT_CERT).into()),
            key: PemSource::Inline(pem("PRIVATE KEY", CLIENT_KEY).into()),
        }),
        exec: Some(ExecSpec {
            api_version: "client.authentication.k8s.io/v1".to_string(),
            command: "/usr/local/bin/aws".to_string(),
            args: vec![EXEC_ARG.to_string().into()],
            env: vec![ExecEnvVar {
                name: "AWS_PROFILE".to_string(),
                value: EXEC_ENV.to_string().into(),
            }],
            interactive_mode: ExecInteractiveMode::IfAvailable,
            provide_cluster_info: false,
            install_hint: None,
        }),
        unsupported: None,
    };
    tracing::debug!(?auth, context = CONTEXT_NAME, "auth resolved");
    let progress = AuthProgress::Connecting {
        plugin: Some("aws".to_string()),
        started_at: 0,
        stderr_tail: vec![format!("error: {PLUGIN_STDERR}")],
    };
    tracing::trace!(?progress, "plugin progress");
    // The failed state carries the stderr of the run that failed.
    let failed = AuthProgress::Failed {
        code: kd_api::Code::AuthCredentialsExpired,
        params: kd_core::live::params_of([("plugin", Some("aws".to_string()))]),
        stderr_tail: vec![format!("error: {PLUGIN_STDERR}")],
    };
    tracing::trace!(?failed, "plugin failed");
    tracing::warn!(progress = ?failed, "connection failed");
    let mut dump = b"rc noise\n".to_vec();
    write_env_dump(
        &mut dump,
        "0123456789abcdef0123456789abcdef",
        [("AWS_SECRET_ACCESS_KEY".to_string(), DUMP_VALUE.to_string())],
    )
    .expect("dump");
    let env = parse_env_dump(&dump, "0123456789abcdef0123456789abcdef").expect("parse");
    tracing::trace!(?env, "login environment read");
    let object = RawObject::from_json(format!(
        r#"{{"metadata":{{"annotations":{{"kubectl.kubernetes.io/last-applied-configuration":"{LAST_APPLIED}"}}}},"data":{{"password":"{}"}}}}"#,
        base64(SECRET_VALUE.as_bytes())
    ))
    .expect("raw object");
    tracing::trace!(?object, "object received");
    // "Afficher les valeurs" and the YAML tab of a Secret: their events print no value.
    let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db");
    let shown = Event::SecretValuesShown {
        secret: secret.clone(),
        resource_version: Some("42".to_string()),
        values: vec![
            SecretValue {
                key: "password".to_string(),
                value: RevealedValue::new(RevealedEncoding::Text, SECRET_VALUE.to_string().into()),
            },
            SecretValue {
                key: "binary".to_string(),
                value: RevealedValue::new(
                    RevealedEncoding::Base64,
                    base64(SECRET_VALUE.as_bytes()).into(),
                ),
            },
        ],
    };
    tracing::trace!(event = ?shown, "secret values shown");
    let yaml = Event::YamlReady {
        key: secret,
        text: YamlText::new(format!(
            "apiVersion: v1\nkind: Secret\ndata:\n  password: {}\n",
            base64(SECRET_VALUE.as_bytes())
        )),
        metadata_only: false,
    };
    tracing::trace!(event = ?yaml, "yaml ready");
    // The content of a Helm release: its event prints counts only.
    let text = || {
        Some(RevealedValue::new(
            RevealedEncoding::Text,
            SECRET_VALUE.to_string().into(),
        ))
    };
    let release = Event::ReleaseShown {
        release: kd_api::helm::release_key("payments", "ledger"),
        revision: 3,
        content: Box::new(kd_api::helm::ReleaseContent {
            chart: None,
            description: text(),
            notes: text(),
            user_values: text(),
            all_values: text(),
            objects: Vec::new(),
            more_objects: 0,
        }),
    };
    tracing::trace!(event = ?release, "helm release shown");
    change_a_release();
    run_a_shell();
    start_a_debug_container();
    copy_a_file();
    // The edit of a Secret: its draft, as the UI sends it, prints its length only.
    let review = kd_api::Command::ReviewEdit {
        object: ObjectKey::namespaced(Kind::Secret, "payments", "db"),
        draft: kd_api::EditDraft::new(format!(
            "apiVersion: v1\nkind: Secret\nstringData:\n  password: {SECRET_VALUE}\n"
        )),
    };
    tracing::trace!(command = ?review, "edit reviewed");
    let proxy = ProxyUrl::new(format!("http://user:{BASIC_PASSWORD}@proxy.test:3128"));
    tracing::debug!(?proxy, "proxy selected");

    // As raw text with a token shape: the redaction layer.
    tracing::trace!("request header authorization: Bearer {BEARER_TOKEN}");
    tracing::debug!(header = %format!("Bearer {JWT}"), "sent");
    tracing::info!("token from file {JWT}");
    tracing::warn!("aws key id {AWS_KEY_ID} rejected");
    tracing::error!("gcloud token {GOOGLE_TOKEN} expired");
    tracing::trace!(token = EKS_TOKEN, "eks token");
    tracing::trace!(
        "proxy auth Basic {}",
        base64(format!("user:{BASIC_PASSWORD}").as_bytes())
    );
    tracing::trace!("client key {}", pem("RSA PRIVATE KEY", CLIENT_KEY));
    tracing::trace!("client certificate {}", pem("CERTIFICATE", CLIENT_CERT));
    // Encoded forms: kubeconfig `*-data` fields, Secret data, URL parameters.
    tracing::trace!(
        "client-key-data: {}",
        base64(pem("PRIVATE KEY", CLIENT_KEY).as_bytes())
    );
    tracing::trace!(
        "client-certificate-data: {}",
        base64(pem("CERTIFICATE", CLIENT_CERT).as_bytes())
    );
    tracing::trace!("secret data token: {}", base64(JWT.as_bytes()));
    tracing::debug!("oidc callback /callback?q=a%3D{JWT}&state=s");
    tracing::info!("openshift login with {OPENSHIFT_TOKEN}");

    // The HTTP crates: capped at warn, whatever the level.
    tracing::trace!(target: "hyper::proto::h1::io", "read body {HTTP_BODY} {SECRET_VALUE}");
    tracing::debug!(target: "hyper_util::client::legacy", "headers Bearer-less {HTTP_BODY}");
    tracing::info!(target: "kube_client::client", "response {HTTP_BODY}");
    tracing::debug!(target: "h2::codec::framed_read", "frame {HTTP_BODY}");
    tracing::trace!(target: "tower_http::trace", "body {HTTP_BODY}");
    tracing::info!(target: "rustls::client", "key log {CLIENT_KEY}");
    tracing::debug!(target: "reqwest::connect", "proxy {BASIC_PASSWORD}");
    let span = tracing::trace_span!(target: "hyper::client", "request", body = HTTP_BODY);
    span.in_scope(|| tracing::info!("inside an HTTP span"));
    tracing::warn!(target: "hyper::client", "{CAPPED_WARNING} {CONTEXT_NAME}");

    // Names stay, at trace.
    tracing::trace!(
        context = CONTEXT_NAME,
        namespace = "payments",
        "{MARKER_LINE}"
    );
}

#[test]
fn no_item_of_the_canonical_list_reaches_the_log_files() {
    let dir = scratch("logs");
    let config = LogConfig {
        dir: dir.clone(),
        level: LogLevel::Trace,
    };
    let guard = logging::init(&config).expect("logging");
    assert!(logging::init(&config).is_err(), "init twice");
    log_everything();
    drop(guard);

    let mut text = String::new();
    for entry in std::fs::read_dir(&dir).expect("log folder") {
        let path = entry.expect("entry").path();
        text.push_str(&String::from_utf8_lossy(
            &std::fs::read(&path).expect("log file"),
        ));
    }
    // The scan is not vacuous: trace lines, names and capped warnings are there.
    assert!(text.contains(MARKER_LINE), "{text}");
    assert!(text.contains(CONTEXT_NAME), "{text}");
    assert!(text.contains(CAPPED_WARNING), "{text}");
    assert!(text.contains("inside an HTTP span"), "{text}");
    assert!(text.contains("[redacted]"), "{text}");

    let witnesses = [
        SECRET_VALUE,
        BEARER_TOKEN,
        CLIENT_KEY,
        CLIENT_CERT,
        BASIC_PASSWORD,
        EXEC_ARG,
        EXEC_ENV,
        PLUGIN_STDERR,
        DUMP_VALUE,
        LAST_APPLIED,
        JWT,
        AWS_KEY_ID,
        GOOGLE_TOKEN,
        EKS_TOKEN,
        HTTP_BODY,
        OPENSHIFT_TOKEN,
        SHELL_TYPED,
        SHELL_SHOWN,
        DEBUG_IMAGE,
        NODE_SAID,
        FILE_NAME,
        FILE_CONTENT,
        HELM_VALUE,
        HELM_SAID,
    ];
    for witness in witnesses {
        assert!(!text.contains(witness), "{witness} logged:\n{text}");
        let encoded = base64(witness.as_bytes());
        assert!(
            !text.contains(&encoded),
            "{witness} logged in base64:\n{text}"
        );
    }
    let basic = base64(format!("user:{BASIC_PASSWORD}").as_bytes());
    assert!(!text.contains(&basic), "basic credentials logged:\n{text}");
    for (label, body) in [("PRIVATE KEY", CLIENT_KEY), ("CERTIFICATE", CLIENT_CERT)] {
        let encoded = base64(pem(label, body).as_bytes());
        assert!(!text.contains(&encoded), "{label} data logged:\n{text}");
        assert!(!text.contains("LS0tLS1CRUdJTi"), "PEM data logged:\n{text}");
    }
    assert!(!text.contains("ZXlK"), "base64 JWT logged:\n{text}");
    assert!(!text.contains("PRIVATE KEY-----"), "PEM logged:\n{text}");
}
