//! Helpers of the `kind_*` integration tests of kd-shell: the live host (and the `kd`
//! binary) against a real API server, the local kind cluster `kd-it` of
//! `tests/kind/it.sh`. Only the public API of kd-shell is used.
//!
//! # Opt-in
//!
//! These tests run only when `KD_IT_KIND=1` is set and `private/kd-it.kubeconfig`
//! exists; otherwise every test prints why it is skipped and passes.
//!
//! # Safety
//!
//! The live host gets the kd-it kubeconfig as its only `--kubeconfig` flag, no home
//! folder (so `~/.kube/config` is never read), a fixed plugin environment (no login
//! shell) and app folders in a temp folder. [`check_kubeconfig`] refuses a kubeconfig
//! whose current context is not `kind-kd-it` on `https://127.0.0.1:<port>`.

#![allow(dead_code)]

pub mod drive;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use kd_api::chain::ChainDocument;
use kd_api::connection::ConnectionState;
use kd_api::{Command as HostCommand, Event, Kind, ObjectKey};
use kd_shell::live::{LiveConfig, LiveHost, LiveTuning, PluginEnv};
use kd_shell::logging::{self, LogConfig, LogGuard, LogLevel};
use kd_shell::settings::AppDirs;
use kd_shell::{HostPhase, HostStatus, generation_of};

/// The only context these tests use.
pub const CONTEXT: &str = "kind-kd-it";

/// Namespaces of the fixtures (`tests/kind/manifests/namespaces.yaml`).
pub const NS_APP: &str = "kd-it-app";
pub const NS_OTHER: &str = "kd-it-other";
pub const NS_GONE: &str = "kd-it-gone";

/// The user name of the restricted ServiceAccount.
pub const SA_USER: &str = "system:serviceaccount:kd-it-app:kd-it-reader";

/// Witness values of `tests/kind/manifests` (plain forms; scans also look for base64).
pub const WITNESSES: [&str; 4] = [
    "kd-it-witness-data-5c1e",
    "kd-it-witness-string-9b7d",
    "kd-it-witness-cm-3e8a",
    "kd-it-witness-provider-71d2",
];

/// The longest wait of a test step against the real server.
pub const STEP: Duration = Duration::from_secs(90);

/// The repository root.
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A file of `private/` (written by `tests/kind/it.sh`).
pub fn private_file(name: &str) -> PathBuf {
    repo_root().join("private").join(name)
}

/// The admin kubeconfig of the kd-it cluster.
pub fn admin_kubeconfig() -> PathBuf {
    private_file("kd-it.kubeconfig")
}

/// The kubeconfig of the restricted ServiceAccount (bearer token file).
pub fn restricted_kubeconfig() -> PathBuf {
    private_file("kd-it-restricted.kubeconfig")
}

/// The kubeconfig whose user is the fake exec plugin.
pub fn exec_kubeconfig() -> PathBuf {
    private_file("kd-it-exec.kubeconfig")
}

/// Whether the kind tests run; prints why not.
pub fn enabled(test: &str) -> bool {
    if std::env::var("KD_IT_KIND").as_deref() != Ok("1") {
        eprintln!("{test}: skipped (set KD_IT_KIND=1 after tests/kind/it.sh up and load)");
        return false;
    }
    if !admin_kubeconfig().is_file() {
        eprintln!(
            "{test}: skipped ({} is missing: run tests/kind/it.sh up and load)",
            admin_kubeconfig().display()
        );
        return false;
    }
    true
}

/// Refuses `kubeconfig` unless its current context is `kind-kd-it` and the server of
/// that context is `https://127.0.0.1:<port>` (read with kubectl, nothing written).
pub fn check_kubeconfig(kubeconfig: &Path) {
    let read = |args: &[&str]| {
        let output = Command::new("kubectl")
            .arg("--kubeconfig")
            .arg(kubeconfig)
            .args(args)
            .output()
            .expect("kubectl runs");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };
    let current = read(&["config", "current-context"]);
    assert_eq!(current, CONTEXT, "refusing {}", kubeconfig.display());
    let server = read(&[
        "config",
        "view",
        "--minify",
        "--context",
        CONTEXT,
        "-o",
        "jsonpath={.clusters[0].cluster.server}",
    ]);
    let port = server.strip_prefix("https://127.0.0.1:");
    let local =
        port.is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    assert!(
        local,
        "refusing: server {server} is not https://127.0.0.1:<port>"
    );
}

/// `kubectl` on the kd-it cluster with the admin kubeconfig; returns stdout.
pub fn kubectl(args: &[&str]) -> String {
    let output = Command::new("kubectl")
        .arg("--kubeconfig")
        .arg(admin_kubeconfig())
        .arg("--context")
        .arg(CONTEXT)
        .args(args)
        .output()
        .expect("kubectl runs");
    assert!(
        output.status.success(),
        "kubectl {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The number of objects `kubectl get <resource>` lists (`None`: all namespaces).
pub fn kubectl_count(resource: &str, namespace: Option<&str>) -> usize {
    let mut args = vec!["get", resource, "--no-headers", "-o", "name"];
    match namespace {
        Some(namespace) => args.extend(["-n", namespace]),
        None => args.push("--all-namespaces"),
    }
    kubectl(&args)
        .lines()
        .filter(|line| !line.is_empty())
        .count()
}

/// The STATUS column of `kubectl get pods -n <namespace>`, by Pod name.
pub fn kubectl_statuses(namespace: &str) -> BTreeMap<String, String> {
    kubectl(&["get", "pods", "-n", namespace, "--no-headers"])
        .lines()
        .filter_map(|line| {
            let columns: Vec<&str> = line.split_whitespace().collect();
            match columns.as_slice() {
                [name, _ready, status, ..] => Some(((*name).to_string(), (*status).to_string())),
                _ => None,
            }
        })
        .collect()
}

/// The log folder of this test binary: logging runs at `trace` for the whole process
/// (installed once), so that the witness scans also cover the logs.
pub fn log_dir() -> &'static Path {
    static LOGS: OnceLock<(PathBuf, Option<LogGuard>)> = OnceLock::new();
    let (dir, _) = LOGS.get_or_init(|| {
        let binary = std::env::current_exe()
            .ok()
            .and_then(|path| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| String::from("kind"));
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("kd-shell-kind-logs")
            .join(binary);
        let _ = std::fs::remove_dir_all(&dir);
        let guard = logging::init(&LogConfig {
            dir: dir.clone(),
            level: LogLevel::Trace,
        })
        .ok();
        (dir, guard)
    });
    dir
}

/// App folders in a temp folder, and the live configuration of one kubeconfig.
pub struct Fixture {
    pub dir: tempfile::TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        // Logging first: the host logs from its first step.
        let _ = log_dir();
        Fixture {
            dir: tempfile::tempdir().expect("temp folder"),
        }
    }

    pub fn dirs(&self) -> AppDirs {
        let root = self.dir.path();
        AppDirs {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            logs: root.join("logs"),
        }
    }

    /// The live configuration of `kubeconfig` with context `kind-kd-it`: no home
    /// folder, a fixed plugin environment, short watch timeouts.
    pub fn config(&self, kubeconfig: &Path) -> LiveConfig {
        check_kubeconfig(kubeconfig);
        let mut config = LiveConfig::new(
            self.dirs(),
            PluginEnv::Fixed(vec![("PATH".to_string(), "/usr/bin:/bin".to_string())]),
        );
        config.kubeconfig_flags = vec![kubeconfig.to_path_buf()];
        config.kubeconfig_env = None;
        config.home = None;
        config.context = Some(CONTEXT.to_string());
        config.tuning = LiveTuning {
            plugin_timeout: Duration::from_secs(15),
            reconnect_after: Duration::from_secs(5),
            ..LiveTuning::default()
        };
        config
    }

    /// Every byte of every file under the cache and data folders (store, `-wal`,
    /// `-shm`, approvals, fingerprints).
    pub fn stored_bytes(&self) -> Vec<u8> {
        bytes_under(&[self.dir.path().join("cache"), self.dir.path().join("data")])
    }
}

impl Default for Fixture {
    fn default() -> Self {
        Fixture::new()
    }
}

/// Every byte of every file under `folders`.
pub fn bytes_under(folders: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut folders = folders.to_vec();
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(content) = std::fs::read(&path) {
                bytes.extend(content);
            }
        }
    }
    bytes
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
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

/// Every witness found in `bytes` (plain or base64, without padding).
pub fn witnesses_in(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut found = Vec::new();
    for witness in WITNESSES {
        if text.contains(witness) {
            found.push(witness.to_string());
        }
        let encoded = base64(witness.as_bytes());
        if text.contains(encoded.trim_end_matches('=')) {
            found.push(format!("base64({witness})"));
        }
    }
    found
}

/// Waits until the host is connected, every list is done, and `ready` holds.
pub fn wait_live(host: &LiveHost, mut ready: impl FnMut(&HostStatus) -> bool) {
    let ok = host.wait_for(STEP, |status| {
        status.connection.state == ConnectionState::Connected
            && status.phase == HostPhase::Live
            && ready(status)
    });
    assert!(ok, "not live: {:#?}", host.status());
}

/// The Pod rows of the host, `namespace/name` to STATUS.
pub fn pod_statuses(host: &LiveHost) -> BTreeMap<String, String> {
    let view = host.pods().load();
    view.window(0, view.row_count())
        .filter(|row| !row.deleted)
        .map(|row| {
            let namespace = row.key.namespace.as_deref().unwrap_or_default();
            (format!("{namespace}/{}", row.key.name), row.status.clone())
        })
        .collect()
}

/// The Pod rows of `namespace`, name to STATUS.
pub fn pod_statuses_in(host: &LiveHost, namespace: &str) -> BTreeMap<String, String> {
    let prefix = format!("{namespace}/");
    pod_statuses(host)
        .into_iter()
        .filter_map(|(key, status)| {
            key.strip_prefix(&prefix)
                .map(|name| (name.to_string(), status))
        })
        .collect()
}

/// The key of a Pod.
pub fn pod(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, namespace, name)
}

/// Asks the host for the chain of `start` and waits for it.
pub fn chain_of(host: &LiveHost, start: &ObjectKey) -> Box<ChainDocument> {
    let events = host.events();
    events.drain();
    host.send(
        generation_of(&host.pods().load()),
        HostCommand::RequestChain {
            start: start.clone(),
        },
    )
    .expect("command sent");
    let deadline = Instant::now() + STEP;
    while Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(100))
            && let Event::ChainUpdated { chain } = message.body
            && &chain.start == start
        {
            return chain;
        }
    }
    panic!("no chain for {start:?}");
}

/// A copy of the exec kubeconfig in `dir` whose plugin also appends a line to `marker`
/// each time it runs (`KD_IT_EXEC_MARKER`).
pub fn exec_kubeconfig_with_marker(dir: &Path, marker: &Path) -> PathBuf {
    let text = std::fs::read_to_string(exec_kubeconfig()).expect("exec kubeconfig");
    let anchor = "        env:\n";
    assert!(text.contains(anchor), "unexpected exec kubeconfig layout");
    let lines = format!(
        "{anchor}          - name: KD_IT_EXEC_MARKER\n            value: {}\n",
        marker.display()
    );
    let path = dir.join("kd-it-exec.kubeconfig");
    std::fs::write(&path, text.replacen(anchor, &lines, 1)).expect("kubeconfig copy");
    path
}

/// How many times the plugin of [`exec_kubeconfig_with_marker`] ran.
pub fn plugin_runs(marker: &Path) -> usize {
    std::fs::read_to_string(marker)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}
