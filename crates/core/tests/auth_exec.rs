//! Exec plugin credential sources, with fake plugins written as shell scripts.
//!
//! These tests run real child processes, so they use the real clock with short
//! timeouts (a paused tokio clock would fire the timeouts while the child runs).

#![cfg(unix)]

mod auth_support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use auth_support::*;
use kd_api::Code;
use kd_core::auth::{credential_source, exec_approval};
use kd_core::live::{
    AuthError, AuthProgress, CredentialSource, ExecInteractiveMode, HasCode, RefreshReason,
};
use secrecy::ExposeSecret;

fn source(
    context: &kd_core::live::ContextSpec,
    options: kd_core::auth::AuthOptions,
) -> Arc<dyn CredentialSource> {
    credential_source(context, options).expect("source")
}

fn bearer(credentials: &kd_core::live::Credentials) -> String {
    credentials
        .bearer
        .as_ref()
        .map(|token| token.expose_secret().to_string())
        .unwrap_or_default()
}

#[tokio::test]
async fn v1_plugin_gives_a_token_with_the_prepared_environment() {
    let dir = FakeDir::new();
    let expiry = rfc3339_in(3600);
    dir.file(
        "cred.json",
        &token_credential(V1, "token-v1", Some(&expiry)),
    );
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "env > '{}'\ncat '{}'",
            dir.path("env.txt").display(),
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &["get-token", "--cluster", "c1"]));
    let options = approved_options(&context);
    let source = source(&context, options);
    let credentials = source.current().await.expect("credentials");
    assert_eq!(bearer(&credentials), "token-v1");
    assert_eq!(credentials.serial, 1);
    assert!(credentials.expires_at.is_some());
    assert!(credentials.client_identity.is_none());
    assert_eq!(*source.progress().borrow(), AuthProgress::Idle);

    let env = std::fs::read_to_string(dir.path("env.txt")).expect("env dump");
    assert!(env.contains("FAKE_PLUGIN_ENV=from-exec-env"), "{env}");
    assert!(env.contains("PATH=/usr/bin:/bin"), "{env}");
    assert!(
        env.contains(&format!("KUBECONFIG={}", dir.kubeconfig().display())),
        "{env}"
    );
    let info = env
        .lines()
        .find_map(|line| line.strip_prefix("KUBERNETES_EXEC_INFO="))
        .expect("exec info");
    let info: serde_json::Value = serde_json::from_str(info).expect("exec info json");
    assert_eq!(info["apiVersion"], V1);
    assert_eq!(info["kind"], "ExecCredential");
    assert_eq!(info["spec"]["interactive"], false);
    assert!(info["spec"].get("cluster").is_none());
    // Nothing comes from the environment of the test process.
    assert!(!env.contains("CARGO"), "{env}");

    // Cached: a second call does not run the plugin again.
    std::fs::remove_file(dir.path("env.txt")).expect("remove");
    let again = source.current().await.expect("cached");
    assert_eq!(again.serial, 1);
    assert!(!dir.path("env.txt").exists());
}

#[tokio::test]
async fn v1beta1_plugin_gets_the_cluster_when_asked() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1BETA1, "token-beta", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "printf '%s' \"$KUBERNETES_EXEC_INFO\" > '{}'\ncat '{}'",
            dir.path("info.json").display(),
            dir.path("cred.json").display()
        ),
    );
    let mut spec = exec_spec(&plugin, &[]);
    spec.api_version = V1BETA1.to_string();
    spec.provide_cluster_info = true;
    let context = exec_context(&dir, spec);
    let source = source(&context, approved_options(&context));
    let credentials = source.current().await.expect("credentials");
    assert_eq!(bearer(&credentials), "token-beta");
    assert_eq!(credentials.expires_at, None);
    let info: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path("info.json")).expect("info"))
            .expect("json");
    assert_eq!(info["apiVersion"], V1BETA1);
    assert_eq!(info["spec"]["cluster"]["server"], "https://k8s.test:6443");
}

#[tokio::test]
async fn plugin_can_give_a_client_certificate() {
    let dir = FakeDir::new();
    let certificate =
        "-----BEGIN CERTIFICATE-----\\nd2l0bmVzcy1jZXJ0\\n-----END CERTIFICATE-----\\n";
    let key = "-----BEGIN PRIVATE KEY-----\\nd2l0bmVzcy1rZXk=\\n-----END PRIVATE KEY-----\\n";
    dir.file(
        "cred.json",
        &format!(
            r#"{{"apiVersion":"{V1}","kind":"ExecCredential","status":{{"clientCertificateData":"{certificate}","clientKeyData":"{key}","expirationTimestamp":"{}"}}}}"#,
            rfc3339_in(3600)
        ),
    );
    let plugin = dir.script(
        "fake-plugin",
        &format!("cat '{}'", dir.path("cred.json").display()),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let credentials = source.current().await.expect("credentials");
    assert!(credentials.bearer.is_none());
    let identity = credentials.client_identity.expect("identity");
    assert!(
        identity
            .certificate_pem
            .expose_secret()
            .contains("BEGIN CERTIFICATE")
    );
    assert!(
        identity
            .key_pem
            .expose_secret()
            .contains("BEGIN PRIVATE KEY")
    );
    assert_eq!(credentials.serial, 1);
}

#[tokio::test]
async fn slow_plugin_hits_the_timeout_and_is_killed() {
    let dir = FakeDir::new();
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "echo $$ > '{}'\necho 'waiting for the identity provider' >&2\nexec sleep 30",
            dir.path("pid").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let options = options(Duration::from_millis(400), Duration::from_secs(20));
    approve(&context, &options);
    let source = source(&context, options);
    let start = Instant::now();
    let error = source.current().await.expect_err("timeout");
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(
        error,
        AuthError::PluginTimeout {
            plugin: "fake-plugin".to_string(),
            seconds: 1
        }
    );
    assert_eq!(error.code(), Code::AuthPluginTimeout);
    let pid: u32 = std::fs::read_to_string(dir.path("pid"))
        .expect("pid")
        .trim()
        .parse()
        .expect("pid number");
    assert!(wait_until(Duration::from_secs(5), || !process_alive(pid)).await);
    let progress = source.progress().borrow().clone();
    let AuthProgress::Failed {
        code,
        params,
        stderr_tail,
    } = progress
    else {
        panic!("not failed: {progress:?}");
    };
    assert_eq!((code, params), (Code::AuthPluginTimeout, error.params()));
    // What the plugin printed, if the run read it before the timeout fired (a loaded
    // machine may not have started the plugin yet), and nothing else. The cancel test
    // checks the stderr of a killed run without depending on time.
    assert!(
        stderr_tail.is_empty() || stderr_tail == ["waiting for the identity provider"],
        "{} lines",
        stderr_tail.len()
    );
}

#[tokio::test]
async fn a_device_code_extends_the_timeout() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token-sso", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "echo 'Open https://device.example.test/activate in a browser' >&2\n\
             echo 'Then enter the code:' >&2\n\
             echo '' >&2\n\
             echo 'WDJB-MJHT' >&2\n\
             sleep 1.5\n\
             cat '{}'",
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let options = options(Duration::from_millis(700), Duration::from_secs(20));
    approve(&context, &options);
    let source = source(&context, options);
    let log = ProgressLog::start(&source);
    let start = Instant::now();
    let credentials = source.current().await.expect("the extended timeout holds");
    assert!(start.elapsed() >= Duration::from_millis(1400));
    assert_eq!(bearer(&credentials), "token-sso");
    tokio::time::sleep(Duration::from_millis(50)).await;
    // The URL comes first, the code three lines later: the last update has both.
    let interactive = log
        .updates()
        .into_iter()
        .rev()
        .find_map(|progress| match progress {
            AuthProgress::Interactive {
                url, device_code, ..
            } => Some((url, device_code)),
            _ => None,
        })
        .expect("interactive progress");
    assert_eq!(
        interactive,
        (
            Some("https://device.example.test/activate".to_string()),
            Some("WDJB-MJHT".to_string())
        )
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_kills_the_whole_process_group() {
    let dir = FakeDir::new();
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "sleep 300 &\necho $! > '{}'\necho $$ > '{}'\n\
             echo 'waiting for the browser sign-in' >&2\nexec sleep 300",
            dir.path("grandchild").display(),
            dir.path("pid").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let waiting = vec!["waiting for the browser sign-in".to_string()];
    let mut progress = source.progress();
    let running = Arc::clone(&source);
    let task = tokio::spawn(async move { running.current().await });
    let pid_file = dir.path("pid");
    assert!(wait_until(Duration::from_secs(5), || file_complete(&pid_file)).await);
    let read_pid = |name: &str| -> u32 {
        std::fs::read_to_string(dir.path(name))
            .expect("pid file")
            .trim()
            .parse()
            .expect("pid")
    };
    let (grandchild, leader) = (read_pid("grandchild"), read_pid("pid"));
    assert!(process_alive(grandchild));
    // The run has read the line before the cancel.
    tokio::time::timeout(
        Duration::from_secs(10),
        progress.wait_for(|progress| {
            matches!(
                progress,
                AuthProgress::Connecting { stderr_tail, .. } if *stderr_tail == waiting
            )
        }),
    )
    .await
    .expect("the line is shown")
    .map(|_| ())
    .expect("source alive");
    source.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("cancel is quick")
        .expect("task");
    let error = result.expect_err("cancelled");
    assert_eq!(
        error,
        AuthError::PluginCancelled {
            plugin: "fake-plugin".to_string()
        }
    );
    // The failure of the killed run carries what it printed.
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthPluginCancelled,
            params: error.params(),
            stderr_tail: waiting,
        }
    );
    assert!(wait_until(Duration::from_secs(5), || !process_alive(grandchild)).await);
    assert!(wait_until(Duration::from_secs(5), || !process_alive(leader)).await);
    // The cancel is latched: nothing runs again until the user retries.
    assert!(matches!(
        source.current().await,
        Err(AuthError::PluginCancelled { .. })
    ));
}

#[tokio::test]
async fn plugin_missing_from_the_path_is_reported() {
    let dir = FakeDir::new();
    let mut spec = exec_spec(std::path::Path::new("kd-fake-missing-plugin"), &[]);
    spec.command = "kd-fake-missing-plugin".to_string();
    let context = exec_context(&dir, spec);
    let mut options = options(Duration::from_secs(5), Duration::from_secs(20));
    options.path_source = Some("zsh -il (0.4 s)".to_string());
    let expected = AuthError::PluginNotFound {
        plugin: "kd-fake-missing-plugin".to_string(),
        path_source: Some("zsh -il (0.4 s)".to_string()),
    };
    assert_eq!(
        exec_approval(&context, &options).err(),
        Some(expected.clone())
    );
    let source = source(&context, options);
    let error = source.current().await.expect_err("not found");
    assert_eq!(error, expected);
    assert_eq!(error.code(), Code::AuthPluginNotFound);
}

#[tokio::test]
async fn a_bare_name_is_found_on_the_extra_path() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token-extra", None));
    dir.script(
        "kd-fake-plugin",
        &format!("cat '{}'", dir.path("cred.json").display()),
    );
    let mut spec = exec_spec(std::path::Path::new("kd-fake-plugin"), &[]);
    spec.command = "kd-fake-plugin".to_string();
    let context = exec_context(&dir, spec);
    let mut options = options(Duration::from_secs(5), Duration::from_secs(20));
    options.extra_path = vec![dir.dir.path().to_path_buf()];
    let approval = exec_approval(&context, &options)
        .expect("found")
        .expect("plugin");
    assert_eq!(approval.program, dir.path("kd-fake-plugin"));
    assert!(!approval.approved);
    approve(&context, &options);
    let source = source(&context, options);
    assert_eq!(
        bearer(&source.current().await.expect("credentials")),
        "token-extra"
    );
}

#[tokio::test]
async fn an_unapproved_plugin_never_runs() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token-approved", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\ncat '{}'",
            count_line(&dir),
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &["--profile", "dev"]));
    let options = options(Duration::from_secs(5), Duration::from_secs(20));
    let source = source(&context, options.clone());
    let error = source.current().await.expect_err("not approved");
    assert_eq!(
        error,
        AuthError::PluginNotApproved {
            plugin: "fake-plugin".to_string()
        }
    );
    assert_eq!(dir.runs(), 0);

    // The user approves in the UI, then retries.
    approve(&context, &options);
    assert!(source.current().await.is_err(), "the failure is latched");
    let credentials = source
        .refresh(RefreshReason::UserRetry)
        .await
        .expect("approved now");
    assert_eq!(bearer(&credentials), "token-approved");
    assert_eq!(dir.runs(), 1);
}

#[tokio::test]
async fn changing_an_argument_asks_for_approval_again() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\ncat '{}'",
            count_line(&dir),
            dir.path("cred.json").display()
        ),
    );
    let approved = exec_context(&dir, exec_spec(&plugin, &["--profile", "dev"]));
    let options = options(Duration::from_secs(5), Duration::from_secs(20));
    approve(&approved, &options);
    let changed = exec_context(&dir, exec_spec(&plugin, &["--profile", "prod"]));
    let before = exec_approval(&approved, &options)
        .expect("ok")
        .expect("plugin");
    let after = exec_approval(&changed, &options)
        .expect("ok")
        .expect("plugin");
    assert!(before.approved);
    assert!(!after.approved);
    assert_ne!(before.fingerprint, after.fingerprint);
    let error = source(&changed, options.clone())
        .current()
        .await
        .expect_err("re-approval needed");
    assert_eq!(error.code(), Code::AuthPluginNotApproved);
    assert_eq!(dir.runs(), 0);
    assert!(source(&approved, options).current().await.is_ok());
    assert_eq!(dir.runs(), 1);
}

#[tokio::test]
async fn expiring_credentials_are_refreshed() {
    let dir = FakeDir::new();
    dir.file(
        "first.json",
        &token_credential(V1, "token-1", Some(&rfc3339_in(2))),
    );
    dir.file(
        "second.json",
        &token_credential(V1, "token-2", Some(&rfc3339_in(3600))),
    );
    dir.file(
        "third.json",
        &token_credential(V1, "token-3", Some(&rfc3339_in(3600))),
    );
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\ncase \"$n\" in 1) cat '{}';; 2) cat '{}';; *) cat '{}';; esac",
            count_line(&dir),
            dir.path("first.json").display(),
            dir.path("second.json").display(),
            dir.path("third.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let first = source.current().await.expect("first");
    assert_eq!((bearer(&first).as_str(), first.serial), ("token-1", 1));
    // Valid for less than the margin: used for half of its life, then obtained again.
    assert_eq!(source.current().await.expect("cached").serial, 1);
    assert_eq!(dir.runs(), 1);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let second = source.current().await.expect("second");
    assert_eq!((bearer(&second).as_str(), second.serial), ("token-2", 2));
    let third = source.current().await.expect("third");
    assert_eq!(third.serial, 2);
    assert_eq!(dir.runs(), 2);
    // A 401 refreshes once more.
    let after_401 = source
        .refresh(RefreshReason::Unauthorized)
        .await
        .expect("refresh");
    assert_eq!(
        (bearer(&after_401).as_str(), after_401.serial),
        ("token-3", 3)
    );
    assert_eq!(dir.runs(), 3);
    // A late 401 for the older token gets the new one without a run.
    let late_401 = source
        .refresh(RefreshReason::Unauthorized)
        .await
        .expect("cached");
    assert_eq!(late_401.serial, 3);
    assert_eq!(dir.runs(), 3);
}

#[tokio::test]
async fn a_short_lived_token_is_not_fetched_on_every_call() {
    let dir = FakeDir::new();
    dir.file(
        "cred.json",
        &token_credential(V1, "token-30s", Some(&rfc3339_in(30))),
    );
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\ncat '{}'",
            count_line(&dir),
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    for _ in 0..5 {
        assert_eq!(source.current().await.expect("credentials").serial, 1);
    }
    assert_eq!(dir.runs(), 1);
}

#[tokio::test]
async fn a_401_to_the_same_token_again_is_latched() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token-same", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\necho \"token from the cache, run $n\" >&2\ncat '{}'",
            count_line(&dir),
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    assert_eq!(source.current().await.expect("first").serial, 1);
    let error = source
        .refresh(RefreshReason::Unauthorized)
        .await
        .expect_err("the server refuses the token the plugin gives back");
    assert_eq!(error, AuthError::Unauthorized);
    assert_eq!(error.code(), Code::AuthUnauthorized);
    assert_eq!(dir.runs(), 2);
    // Latched: neither requests nor 401s run the plugin again.
    assert_eq!(source.current().await.expect_err("latched"), error);
    assert_eq!(
        source
            .refresh(RefreshReason::Unauthorized)
            .await
            .expect_err("latched"),
        error
    );
    assert_eq!(dir.runs(), 2);
    // The stderr of the run that gave the refused token back, not of the first run.
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthUnauthorized,
            params: error.params(),
            stderr_tail: vec!["token from the cache, run 2".to_string()],
        }
    );
    // The user retries (after fixing the mapping, for example).
    assert!(source.refresh(RefreshReason::UserRetry).await.is_ok());
    assert_eq!(dir.runs(), 3);
}

#[tokio::test]
async fn an_expired_sso_session_reports_expired_credentials() {
    let dir = FakeDir::new();
    let plugin = dir.script(
        "aws",
        "echo 'Error when retrieving token from sso: Token has expired and refresh failed' >&2\n\
         exit 255",
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let error = source.current().await.expect_err("expired");
    assert_eq!(
        error,
        AuthError::CredentialsExpired {
            plugin: Some("aws".to_string())
        }
    );
    assert_eq!(error.code(), Code::AuthCredentialsExpired);
    // The failed state carries the stderr that said so; the error never does.
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthCredentialsExpired,
            params: error.params(),
            stderr_tail: vec![
                "Error when retrieving token from sso: Token has expired and refresh failed"
                    .to_string()
            ],
        }
    );
    assert!(!format!("{error} {error:?}").contains("sso"));

    // Any other failure stays a plugin failure.
    let other = dir.script("other", "echo 'cluster c1 not found' >&2\nexit 1");
    let context = exec_context(&dir, exec_spec(&other, &[]));
    let error = source_for(&context).current().await.expect_err("fails");
    assert_eq!(error.code(), Code::AuthPluginFailed);
}

fn source_for(context: &kd_core::live::ContextSpec) -> Arc<dyn CredentialSource> {
    source(context, approved_options(context))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_the_caller_keeps_the_login_running() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token-sso", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\n\
             echo 'Open https://device.example.test/activate and enter the code WDJB-MJHT' >&2\n\
             sleep 1.5\n\
             cat '{}'",
            count_line(&dir),
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let (leader, queued) = tokio::join!(
        tokio::time::timeout(Duration::from_millis(300), source.current()),
        async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            source.current().await
        }
    );
    assert!(leader.is_err(), "the first caller gave up");
    let credentials = queued.expect("the run went on for the queued caller");
    assert_eq!(bearer(&credentials), "token-sso");
    assert_eq!(credentials.serial, 1);
    assert_eq!(source.current().await.expect("cached").serial, 1);
    assert_eq!(dir.runs(), 1, "the plugin ran once");
}

#[tokio::test]
async fn already_expired_credentials_are_reported() {
    let dir = FakeDir::new();
    dir.file(
        "cred.json",
        &token_credential(V1, "token-old", Some(&rfc3339_in(-60))),
    );
    let plugin = dir.script("aws", &format!("cat '{}'", dir.path("cred.json").display()));
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let error = source.current().await.expect_err("expired");
    assert_eq!(
        error,
        AuthError::CredentialsExpired {
            plugin: Some("aws".to_string())
        }
    );
    assert_eq!(error.code(), Code::AuthCredentialsExpired);
    let spec = context.auth.exec.as_ref().expect("exec");
    assert_eq!(
        kd_core::auth::relogin_command(spec, &plugin_env()),
        "aws sso login"
    );
}

#[tokio::test]
async fn a_failure_is_latched_until_the_user_retries() {
    let dir = FakeDir::new();
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\necho 'Bearer witness-in-stderr' >&2\nexit 3",
            count_line(&dir)
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let expected = AuthError::PluginFailed {
        plugin: "fake-plugin".to_string(),
        exit_code: Some(3),
    };
    assert_eq!(source.current().await.expect_err("fails"), expected);
    assert!(!expected.to_string().contains("witness"));
    assert_eq!(source.current().await.expect_err("latched"), expected);
    assert_eq!(
        source
            .refresh(RefreshReason::Unauthorized)
            .await
            .expect_err("latched"),
        expected
    );
    assert_eq!(
        source
            .refresh(RefreshReason::Expiring)
            .await
            .expect_err("latched"),
        expected
    );
    assert_eq!(dir.runs(), 1);
    assert!(source.refresh(RefreshReason::UserRetry).await.is_err());
    assert_eq!(dir.runs(), 2);
    let progress = source.progress().borrow().clone();
    assert_eq!(
        progress,
        AuthProgress::Failed {
            code: Code::AuthPluginFailed,
            params: expected.params(),
            stderr_tail: vec!["Bearer [REDACTED]".to_string()],
        }
    );
    assert!(!format!("{progress:?}").contains("Bearer"));
}

#[tokio::test]
async fn a_failed_run_publishes_its_stderr_with_the_failure() {
    let dir = FakeDir::new();
    let plugin = dir.script(
        "fake-plugin",
        "i=1; while [ $i -le 25 ]; do echo \"line $i\" >&2; i=$((i+1)); done\n\
         echo 'Authorization: Bearer witness-failed-bearer' >&2\n\
         echo 'run: aws sso login --profile dev' >&2\n\
         exit 2",
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    // A reader that never looks before the failure (a watch keeps the latest value
    // only, so it misses every `Connecting`) still gets the tail with `Failed`.
    let mut progress = source.progress();
    let error = source.current().await.expect_err("fails");
    assert_eq!(
        error,
        AuthError::PluginFailed {
            plugin: "fake-plugin".to_string(),
            exit_code: Some(2),
        }
    );
    assert!(progress.has_changed().expect("source alive"));
    let failed = progress.borrow_and_update().clone();
    let mut expected: Vec<String> = (8..=25).map(|line| format!("line {line}")).collect();
    expected.push("Authorization: Bearer [REDACTED]".to_string());
    expected.push("run: aws sso login --profile dev".to_string());
    assert_eq!(expected.len(), kd_core::auth::STDERR_TAIL_LINES);
    assert_eq!(
        failed,
        AuthProgress::Failed {
            code: Code::AuthPluginFailed,
            params: error.params(),
            stderr_tail: expected,
        }
    );
    // Neither the error nor the `Debug` of the progress holds a stderr line.
    let debug = format!("{failed:?}");
    assert!(debug.contains("stderr_lines: 20"), "{debug}");
    for text in [debug, error.to_string(), format!("{error:?}")] {
        assert!(!text.contains("line 25"), "{text}");
        assert!(!text.contains("sso"), "{text}");
        assert!(!text.contains("witness"), "{text}");
    }
}

#[tokio::test]
async fn a_retry_never_shows_the_stderr_of_an_earlier_run() {
    let dir = FakeDir::new();
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\nif [ $n -eq 1 ]; then echo 'first run: token has expired' >&2; exit 1; fi\n\
             exit 2",
            count_line(&dir)
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let first = source.current().await.expect_err("first run fails");
    assert_eq!(first.code(), Code::AuthCredentialsExpired);
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthCredentialsExpired,
            params: first.params(),
            stderr_tail: vec!["first run: token has expired".to_string()],
        }
    );
    // The retry fails without a word on stderr: its failure shows no stderr at all.
    let second = source
        .refresh(RefreshReason::UserRetry)
        .await
        .expect_err("second run fails");
    assert_eq!(
        second,
        AuthError::PluginFailed {
            plugin: "fake-plugin".to_string(),
            exit_code: Some(2),
        }
    );
    assert_eq!(dir.runs(), 2);
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthPluginFailed,
            params: second.params(),
            stderr_tail: Vec::new(),
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_callers_share_one_run() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token-shared", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\nsleep 0.3\ncat '{}'",
            count_line(&dir),
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let (first, second, third) = tokio::join!(
        source.current(),
        source.current(),
        source.refresh(RefreshReason::Unauthorized)
    );
    let serials: Vec<u64> = [first, second, third]
        .into_iter()
        .map(|result| result.expect("credentials").serial)
        .collect();
    assert_eq!(serials, vec![1, 1, 1]);
    assert_eq!(dir.runs(), 1);
}

/// Stderr lines with a secret of each kind the sanitizer knows, then two login hints
/// that must survive it (shell lines of a fake plugin).
const WITNESS_STDERR: &str = "echo 'Authorization: Bearer witness-bearer-0123' >&2\n\
     echo 'id token eyJhbGciOiJSUzI1NiJ9.eyJ3aXRuZXNzIjoxfQ.c2ln' >&2\n\
     echo 'google ya29.witness-google' >&2\n\
     echo 'aws AKIAWITNESSWITNESS99' >&2\n\
     echo '{\"status\":{\"token\":\"k8s-aws-v1.witness-eks\"}}' >&2\n\
     echo 'Authorization: Basic d2l0bmVzczpodW50ZXIy' >&2\n\
     echo 'proxy https://alice:witness-pw@proxy.test:3128 refused' >&2\n\
     echo 'password:witness-colon' >&2\n\
     echo '-----BEGIN RSA PRIVATE KEY-----' >&2\n\
     echo 'witnesskeybody' >&2\n\
     echo '-----END RSA PRIVATE KEY-----' >&2\n\
     echo 'enter the code ABCD-EFGH at https://login.example.test/device' >&2";

/// The last line of [`WITNESS_STDERR`], kept as it is.
const DEVICE_HINT: &str = "enter the code ABCD-EFGH at https://login.example.test/device";

/// Checks that the stderr `lines` shown for [`WITNESS_STDERR`] hold no witness and keep
/// both login hints.
fn assert_redacted(lines: &[String]) {
    assert!(!lines.is_empty());
    for line in lines {
        assert!(!line.to_lowercase().contains("witness"), "{line}");
        assert!(!line.contains("eyJ"), "{line}");
        assert!(!line.contains("ya29."), "{line}");
        assert!(!line.contains("AKIA"), "{line}");
        assert!(!line.contains("d2l0bmVz"), "{line}");
    }
    assert!(
        lines
            .iter()
            .any(|line| line == "proxy https://[REDACTED]@proxy.test:3128 refused")
    );
    assert!(lines.iter().any(|line| line == DEVICE_HINT));
}

#[tokio::test]
async fn stderr_is_redacted_but_keeps_the_login_hints() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token", None));
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{WITNESS_STDERR}\nsleep 0.5\ncat '{}'",
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let log = ProgressLog::start(&source);
    source.current().await.expect("credentials");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_redacted(&log.stderr_lines());
    for progress in log.updates() {
        assert!(!format!("{progress:?}").contains("witness"));
    }
}

/// The stderr tail a running state shows.
fn running_tail(progress: &AuthProgress) -> &[String] {
    match progress {
        AuthProgress::Connecting { stderr_tail, .. }
        | AuthProgress::Interactive { stderr_tail, .. } => stderr_tail,
        AuthProgress::Idle | AuthProgress::Failed { .. } => &[],
    }
}

#[tokio::test]
async fn the_stderr_of_a_failed_run_is_redacted_too() {
    let dir = FakeDir::new();
    let go = dir.path("go");
    // Prints the witnesses, waits until the test saw them shown, then fails.
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{WITNESS_STDERR}\nwhile [ ! -f '{}' ]; do sleep 0.05; done\nexit 1",
            go.display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let mut progress = source.progress();
    let running = Arc::clone(&source);
    let task = tokio::spawn(async move { running.current().await });
    let shown = tokio::time::timeout(
        Duration::from_secs(10),
        progress.wait_for(|progress| {
            running_tail(progress).last().map(String::as_str) == Some(DEVICE_HINT)
        }),
    )
    .await
    .expect("the last line is shown")
    .map(|shown| running_tail(&shown).to_vec())
    .expect("source alive");
    std::fs::write(&go, "").expect("go file");
    let error = task.await.expect("task").expect_err("fails");
    assert_eq!(
        error,
        AuthError::PluginFailed {
            plugin: "fake-plugin".to_string(),
            exit_code: Some(1),
        }
    );
    let failed = source.progress().borrow().clone();
    let AuthProgress::Failed {
        code,
        params,
        stderr_tail,
    } = &failed
    else {
        panic!("not failed: {failed:?}");
    };
    assert_eq!((*code, params), (Code::AuthPluginFailed, &error.params()));
    // The tail of the failure is the one the run showed last, sanitized the same way.
    assert_eq!(*stderr_tail, shown);
    assert_redacted(stderr_tail);
    let debug = format!("{failed:?}");
    assert!(
        debug.contains(&format!("stderr_lines: {}", stderr_tail.len())),
        "{debug}"
    );
    for text in [debug, error.to_string(), format!("{error:?}")] {
        assert!(!text.to_lowercase().contains("witness"), "{text}");
        assert!(!text.contains("ABCD-EFGH"), "{text}");
    }
}

#[tokio::test]
async fn interactive_always_needs_a_terminal_and_never_runs() {
    let dir = FakeDir::new();
    let plugin = dir.script("fake-plugin", &count_line(&dir));
    let mut spec = exec_spec(&plugin, &[]);
    spec.interactive_mode = ExecInteractiveMode::Always;
    let context = exec_context(&dir, spec);
    let source = source(&context, approved_options(&context));
    let error = source.current().await.expect_err("needs a tty");
    assert_eq!(error.code(), Code::AuthPluginNeedsTty);
    assert_eq!(dir.runs(), 0);
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthPluginNeedsTty,
            params: error.params(),
            stderr_tail: Vec::new(),
        }
    );
}

#[tokio::test]
async fn invalid_or_oversized_output_is_refused() {
    let dir = FakeDir::new();
    let garbage = dir.script("garbage", "echo 'not an ExecCredential'");
    let context = exec_context(&dir, exec_spec(&garbage, &[]));
    let error = source(&context, approved_options(&context))
        .current()
        .await
        .expect_err("invalid");
    assert_eq!(error.code(), Code::AuthPluginInvalidOutput);

    let huge = dir.script("huge", "head -c 2000000 /dev/zero");
    let context = exec_context(&dir, exec_spec(&huge, &[]));
    let error = source(&context, approved_options(&context))
        .current()
        .await
        .expect_err("too large");
    assert_eq!(error.code(), Code::AuthPluginInvalidOutput);
}

#[tokio::test]
async fn dropping_the_source_kills_a_running_plugin() {
    let dir = FakeDir::new();
    let plugin = dir.script(
        "fake-plugin",
        &format!("echo $$ > '{}'\nexec sleep 300", dir.path("pid").display()),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let pid_file = dir.path("pid");
    {
        let run = source.current();
        tokio::pin!(run);
        let waited = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                tokio::select! {
                    _ = &mut run => break false,
                    () = tokio::time::sleep(Duration::from_millis(20)) => {
                        if file_complete(&pid_file) { break true; }
                    }
                }
            }
        })
        .await;
        assert_eq!(waited, Ok(true));
    }
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("pid")
        .trim()
        .parse()
        .expect("pid");
    // Dropping the caller is not a cancel: the run belongs to the source.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(process_alive(pid));
    drop(source);
    assert!(wait_until(Duration::from_secs(5), || !process_alive(pid)).await);
}

/// A process a plugin started in the background and left running, whose pid the plugin
/// wrote into `pid_file`. Killed when the test ends, passed or failed, so that nothing
/// outlives the test.
struct Leftover {
    pid_file: PathBuf,
}

impl Leftover {
    fn new(dir: &FakeDir) -> Self {
        Leftover {
            pid_file: dir.path("leftover-pid"),
        }
    }

    /// Shell lines that start a process holding the stdout and stderr of the plugin open
    /// for 20 s, then write its pid. `/bin/sleep` by its full path: the plugin PATH is
    /// short.
    fn start_line(&self) -> String {
        format!("/bin/sleep 20 &\necho $! > '{}'", self.pid_file.display())
    }

    /// The pid the plugin wrote.
    fn pid(&self) -> Option<u32> {
        std::fs::read_to_string(&self.pid_file)
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

impl Drop for Leftover {
    fn drop(&mut self) {
        if let Some(pid) = self.pid() {
            // Already gone when a timeout killed the group of the plugin: nothing to do.
            let _ = std::process::Command::new("/bin/kill")
                .args(["-KILL", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

/// A plugin that leaves a process holding its stdout and stderr open (a helper it
/// started, or any process that got the pipes) is done when it exits: the run does not
/// wait for the end of the pipes until the timeout. What it left is not killed.
#[tokio::test]
async fn a_plugin_whose_pipes_stay_open_after_its_exit_gives_its_token() {
    let dir = FakeDir::new();
    dir.file("cred.json", &token_credential(V1, "token-held", None));
    let leftover = Leftover::new(&dir);
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\ncat '{}'",
            leftover.start_line(),
            dir.path("cred.json").display()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    // The timeout is 5 s: a run that waits for the end of the pipes runs into it.
    let credentials = source(&context, approved_options(&context))
        .current()
        .await
        .expect("the token, before the timeout");
    assert_eq!(bearer(&credentials), "token-held");
    let pid = leftover.pid().expect("the plugin wrote the pid");
    assert!(
        process_alive(pid),
        "what a plugin leaves after a normal exit is not killed"
    );
}

/// The same with a plugin that fails: its stderr is shown with the failure, its last
/// line without a newline included.
#[tokio::test]
async fn a_plugin_whose_pipes_stay_open_after_its_exit_reports_its_failure() {
    const EXPIRED: &str =
        "Error when retrieving token from sso: Token has expired and refresh failed";
    let dir = FakeDir::new();
    let leftover = Leftover::new(&dir);
    let plugin = dir.script(
        "fake-plugin",
        &format!(
            "{}\necho 'asking the identity provider' >&2\n\
             printf '%s' '{EXPIRED}' >&2\nexit 255",
            leftover.start_line()
        ),
    );
    let context = exec_context(&dir, exec_spec(&plugin, &[]));
    let source = source(&context, approved_options(&context));
    let error = source.current().await.expect_err("fails");
    assert_eq!(
        error,
        AuthError::CredentialsExpired {
            plugin: Some("fake-plugin".to_string())
        }
    );
    assert_eq!(
        *source.progress().borrow(),
        AuthProgress::Failed {
            code: Code::AuthCredentialsExpired,
            params: error.params(),
            stderr_tail: vec![
                "asking the identity provider".to_string(),
                EXPIRED.to_string()
            ],
        }
    );
    let pid = leftover.pid().expect("the plugin wrote the pid");
    assert!(process_alive(pid));
}
