//! Real child processes on Windows, where the other tests of plugins and port-forwards do not
//! run (their fakes are `/bin/sh` scripts): a plugin named without its extension is found and
//! gives its token, and a port-forward ends with every process it started.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use kd_api::port_forward::ForwardKind;
use kd_core::auth::{AuthOptions, MemoryApprovals, credential_source, exec_approval};
use kd_core::live::{
    AuthSpec, ClusterTarget, ContextSpec, ExecEnvVar, ExecInteractiveMode, ExecSpec, ResolvedEnv,
};
use kd_core::port_forward::{
    CancellationToken, ForwardCommand, ForwardEnd, ForwardTarget, kill_all, run_forward,
};
use secrecy::{ExposeSecret, SecretString};

/// Writes the batch file `name` with the lines of `body` in `folder`.
fn batch(folder: &Path, name: &str, body: &str) -> PathBuf {
    let path = folder.join(name);
    let text = format!("@echo off\n{body}\n").replace('\n', "\r\n");
    std::fs::write(&path, text).expect("a batch file");
    path
}

/// The environment of this process, as the app gives it to its children.
fn environment() -> ResolvedEnv {
    ResolvedEnv::from_pairs(std::env::vars())
}

#[tokio::test]
async fn a_plugin_named_without_its_extension_gives_its_token() {
    let dir = tempfile::tempdir().expect("a folder");
    let folder = dir.path().join("with a space");
    std::fs::create_dir(&folder).expect("a folder");
    let api_version = "client.authentication.k8s.io/v1";
    batch(
        &folder,
        "fake-plugin.cmd",
        &format!(
            r#"echo {{"apiVersion":"{api_version}","kind":"ExecCredential","status":{{"token":"%~1-%FAKE%"}}}}"#
        ),
    );
    // What a Google Cloud SDK puts beside its `.cmd`: no program of Windows.
    std::fs::write(folder.join("fake-plugin"), "#!/bin/sh\n").expect("a script");
    let spec = ExecSpec {
        api_version: api_version.to_string(),
        command: "fake-plugin".to_string(),
        args: vec![SecretString::from("from-argument")],
        env: vec![ExecEnvVar {
            name: "FAKE".to_string(),
            value: SecretString::from("from-environment"),
        }],
        interactive_mode: ExecInteractiveMode::IfAvailable,
        provide_cluster_info: false,
        install_hint: None,
    };
    let context = ContextSpec {
        context_name: "fake".to_string(),
        cluster_name: "fake".to_string(),
        user_name: "fake".to_string(),
        namespace: None,
        target: ClusterTarget::new("https://k8s.test:6443"),
        auth: AuthSpec {
            exec: Some(spec),
            ..AuthSpec::anonymous()
        },
        user_file: dir.path().join("never-written"),
        kubeconfig_files: vec![dir.path().join("never-written")],
    };
    let options = AuthOptions {
        env: environment(),
        extra_path: vec![folder],
        plugin_timeout: Duration::from_secs(30),
        interactive_timeout: Duration::from_secs(30),
        approvals: Arc::new(MemoryApprovals::default()),
        path_source: None,
    };
    let approval = exec_approval(&context, &options)
        .expect("the plugin is found")
        .expect("the context has one");
    options
        .approvals
        .approve(&approval.fingerprint)
        .expect("approved");
    let source = credential_source(&context, options).expect("a source");
    let credentials = source.current().await.expect("credentials");
    let token = credentials.bearer.as_ref().expect("a token");
    assert_eq!(token.expose_secret(), "from-argument-from-environment");
}

/// Whether a `ping` of `address` runs.
fn pings(address: &str) -> bool {
    let query = format!(
        "@(Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | \
         Where-Object CommandLine -like '*{address}*').Count"
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &query])
        .output()
        .expect("PowerShell runs");
    String::from_utf8_lossy(&output.stdout).trim() != "0"
}

/// A `kubectl` that forwards, with a child of its own (as a credential plugin would be): Stop
/// and a quit end both.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_port_forward_ends_with_the_processes_it_started() {
    const LOCAL: u16 = 18_080;
    for (address, quit) in [("127.0.77.1", false), ("127.0.77.2", true)] {
        let dir = tempfile::tempdir().expect("a folder");
        let program = batch(
            dir.path(),
            "kubectl.cmd",
            &format!(
                "echo Forwarding from 127.0.0.1:{LOCAL} -^> 80\n\
                 %SystemRoot%\\System32\\ping.exe -n 120 {address} >nul"
            ),
        );
        let command = ForwardCommand::new(program, Vec::new(), &environment(), None, None);
        let target = ForwardTarget {
            context: "dev".to_string(),
            namespace: "payments".to_string(),
            kind: ForwardKind::Service,
            name: "api".to_string(),
            local: LOCAL,
            remote: 80,
        };
        let stop = CancellationToken::new();
        let (active, listens) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(run_forward(
            command,
            target,
            Duration::from_secs(30),
            move || {
                let _ = active.send(());
            },
            stop.clone(),
        ));
        listens.await.expect("the forward listens");
        while !pings(address) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if quit {
            assert_eq!(kill_all(), 1);
        } else {
            stop.cancel();
        }
        let end = task.await.expect("the forward ends");
        assert_eq!(end, ForwardEnd::Stopped, "a quit is no failure to retry");
        assert!(!pings(address), "its child still runs");
    }
}
