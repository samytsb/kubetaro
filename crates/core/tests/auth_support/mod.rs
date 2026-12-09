//! Helpers of the `auth_*` integration tests: fake exec plugins written as shell
//! scripts into a temporary directory, contexts that point at them, and a recorder of
//! [`AuthProgress`] updates.
//!
//! Nothing here reads a real kubeconfig or the environment of the test process: the
//! plugin environment is built from scratch, and the kubeconfig path is a name in the
//! temporary directory that is never written.

#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kd_core::auth::{AuthOptions, MemoryApprovals, exec_approval};
use kd_core::live::{
    AuthProgress, AuthSpec, ClusterTarget, ContextSpec, CredentialSource, ExecEnvVar,
    ExecInteractiveMode, ExecSpec, ResolvedEnv,
};
use secrecy::SecretString;
use tempfile::TempDir;

/// `apiVersion` of v1 plugins.
pub const V1: &str = "client.authentication.k8s.io/v1";
/// `apiVersion` of v1beta1 plugins.
pub const V1BETA1: &str = "client.authentication.k8s.io/v1beta1";

/// A temporary directory holding fake plugins and their side files.
pub struct FakeDir {
    pub dir: TempDir,
}

impl FakeDir {
    /// A new empty directory.
    pub fn new() -> Self {
        FakeDir {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    /// Absolute path of `name` inside the directory.
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Writes an executable `/bin/sh` script `name` with `body`.
    pub fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
        path
    }

    /// Writes a plain file `name`.
    pub fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, content).expect("write file");
        path
    }

    /// The kubeconfig path given to contexts (never written).
    pub fn kubeconfig(&self) -> PathBuf {
        self.path("kubeconfig-never-written")
    }

    /// How many times a counting script ran (`count` file).
    pub fn runs(&self) -> u32 {
        std::fs::read_to_string(self.path("count"))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0)
    }
}

/// Shell lines that count each run in the `count` file of `dir`.
pub fn count_line(dir: &FakeDir) -> String {
    let count = dir.path("count");
    format!(
        "n=$(cat '{0}' 2>/dev/null || echo 0); n=$((n+1)); echo $n > '{0}'",
        count.display()
    )
}

/// An `ExecCredential` with a token.
pub fn token_credential(api_version: &str, token: &str, expiry: Option<&str>) -> String {
    let expiry = expiry
        .map(|expiry| format!(r#","expirationTimestamp":"{expiry}""#))
        .unwrap_or_default();
    format!(
        r#"{{"apiVersion":"{api_version}","kind":"ExecCredential","status":{{"token":"{token}"{expiry}}}}}"#
    )
}

/// An RFC 3339 timestamp `seconds` from now (negative for the past).
pub fn rfc3339_in(seconds: i64) -> String {
    let now = jiff::Timestamp::now();
    let at = now
        .checked_add(jiff::SignedDuration::from_secs(seconds))
        .expect("timestamp");
    at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// A plugin spec running `command` with `args`.
pub fn exec_spec(command: &Path, args: &[&str]) -> ExecSpec {
    ExecSpec {
        api_version: V1.to_string(),
        command: command.display().to_string(),
        args: args.iter().map(|arg| SecretString::from(*arg)).collect(),
        env: vec![ExecEnvVar {
            name: "FAKE_PLUGIN_ENV".to_string(),
            value: SecretString::from("from-exec-env"),
        }],
        interactive_mode: ExecInteractiveMode::IfAvailable,
        provide_cluster_info: false,
        install_hint: None,
    }
}

/// A context whose user runs `spec`.
pub fn exec_context(dir: &FakeDir, spec: ExecSpec) -> ContextSpec {
    ContextSpec {
        context_name: "fake-context".to_string(),
        cluster_name: "fake-cluster".to_string(),
        user_name: "fake-user".to_string(),
        namespace: None,
        target: ClusterTarget::new("https://k8s.test:6443"),
        auth: AuthSpec {
            exec: Some(spec),
            ..AuthSpec::anonymous()
        },
        user_file: dir.kubeconfig(),
        kubeconfig_files: vec![dir.kubeconfig()],
    }
}

/// The resolved environment of the tests: a system PATH and nothing else.
pub fn plugin_env() -> ResolvedEnv {
    ResolvedEnv::from_pairs([("PATH".to_string(), "/usr/bin:/bin".to_string())])
}

/// Options with short timeouts and an empty approval store.
pub fn options(normal: Duration, interactive: Duration) -> AuthOptions {
    AuthOptions {
        env: plugin_env(),
        extra_path: Vec::new(),
        plugin_timeout: normal,
        interactive_timeout: interactive,
        approvals: Arc::new(MemoryApprovals::default()),
        path_source: None,
    }
}

/// Approves the plugin of `context` in `options`.
pub fn approve(context: &ContextSpec, options: &AuthOptions) {
    let approval = exec_approval(context, options)
        .expect("plugin resolves")
        .expect("context has a plugin");
    options
        .approvals
        .approve(&approval.fingerprint)
        .expect("approve");
}

/// Options with the default test timeouts (5 s, 20 s) and `context` approved.
pub fn approved_options(context: &ContextSpec) -> AuthOptions {
    let options = options(Duration::from_secs(5), Duration::from_secs(20));
    approve(context, &options);
    options
}

/// Records every progress update of a source.
pub struct ProgressLog {
    updates: Arc<Mutex<Vec<AuthProgress>>>,
}

impl ProgressLog {
    /// Starts recording `source` (needs a tokio runtime).
    pub fn start(source: &Arc<dyn CredentialSource>) -> Self {
        let updates = Arc::new(Mutex::new(Vec::new()));
        let mut receiver = source.progress();
        let sink = Arc::clone(&updates);
        tokio::spawn(async move {
            while receiver.changed().await.is_ok() {
                let progress = receiver.borrow_and_update().clone();
                sink.lock().expect("log").push(progress);
            }
        });
        ProgressLog { updates }
    }

    /// The updates seen so far.
    pub fn updates(&self) -> Vec<AuthProgress> {
        self.updates.lock().expect("log").clone()
    }

    /// Every stderr line shown in any update (the failed state included).
    pub fn stderr_lines(&self) -> Vec<String> {
        self.updates()
            .into_iter()
            .flat_map(|progress| match progress {
                AuthProgress::Connecting { stderr_tail, .. }
                | AuthProgress::Interactive { stderr_tail, .. }
                | AuthProgress::Failed { stderr_tail, .. } => stderr_tail,
                AuthProgress::Idle => Vec::new(),
            })
            .collect()
    }
}

/// Whether the process `pid` still exists (a zombie counts as gone).
pub fn process_alive(pid: u32) -> bool {
    let output = std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let stat = String::from_utf8_lossy(&output.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// Waits (real time) until `condition` holds, up to `limit`.
pub async fn wait_until(limit: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if condition() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    condition()
}

/// Whether `path` holds a whole line (a pid written by `echo`).
pub fn file_complete(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| text.ends_with('\n'))
}
