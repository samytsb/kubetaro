//! Helpers of the `kind_*` integration tests of kd-core: a real API server (the local
//! kind cluster `kd-it` of `tests/kind/it.sh`), reached through the real kubeconfig,
//! auth, transport, watch and identity code.
//!
//! # Opt-in
//!
//! These tests run only when `KD_IT_KIND=1` is set and `private/kd-it.kubeconfig`
//! exists; otherwise every test prints why it is skipped and passes. A plain
//! `cargo test` never touches a cluster.
//!
//! # Safety
//!
//! The only kubeconfig read is `private/kd-it.kubeconfig` (never `~/.kube/config`), and
//! [`KindCluster::open`] refuses it unless its current context is `kind-kd-it` and its
//! server is `https://127.0.0.1:<port>`. Every `kubectl` call passes `--kubeconfig` and
//! `--context kind-kd-it` explicitly.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use kd_core::auth::{AuthOptions, MemoryApprovals, credential_source};
use kd_core::kubeconfig::{Kubeconfig, KubeconfigSources};
use kd_core::live::{
    ApiRequest, ApiResponse, ApiTransport, BoxFuture, ContextSpec, TransportError, WatchEvent,
};
use kd_core::transport::{HyperTransport, TransportOptions};
use kd_core::watch::WatchStream;

/// The only context these tests use.
pub const CONTEXT: &str = "kind-kd-it";

/// Namespaces of the fixtures (`tests/kind/manifests/namespaces.yaml`).
pub const NS_APP: &str = "kd-it-app";
pub const NS_OTHER: &str = "kd-it-other";
pub const NS_GONE: &str = "kd-it-gone";
pub const NS_GOLDEN: &str = "kd-it-golden";

/// Witness values of `tests/kind/manifests` that must never be read (plain forms; the
/// scans also look for their base64 forms).
pub const WITNESSES: [&str; 4] = [
    "kd-it-witness-data-5c1e",
    "kd-it-witness-string-9b7d",
    "kd-it-witness-cm-3e8a",
    "kd-it-witness-provider-71d2",
];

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

/// The kubeconfig whose user is the fake exec plugin of `tests/kind/exec-plugin.sh`.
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

/// A resolved context of the kd-it cluster.
pub struct KindCluster {
    pub spec: ContextSpec,
    pub kubeconfig: PathBuf,
}

impl KindCluster {
    /// The context `kind-kd-it` of `kubeconfig`, after the safety checks: the current
    /// context of the file is `kind-kd-it` and its server is `https://127.0.0.1:<port>`.
    pub fn open(kubeconfig: &Path) -> KindCluster {
        let sources = KubeconfigSources {
            files: vec![kubeconfig.to_path_buf()],
            required: vec![kubeconfig.to_path_buf()],
            ..KubeconfigSources::default()
        };
        let loaded = Kubeconfig::load(&sources).expect("the kd-it kubeconfig loads");
        assert_eq!(
            loaded.current_context(),
            Some(CONTEXT),
            "refusing: the current context of {} is not {CONTEXT}",
            kubeconfig.display()
        );
        let spec = loaded.resolve(Some(CONTEXT)).expect("kind-kd-it resolves");
        assert_local_server(&spec.target.server);
        KindCluster {
            spec,
            kubeconfig: kubeconfig.to_path_buf(),
        }
    }

    /// The admin context.
    pub fn admin() -> KindCluster {
        KindCluster::open(&admin_kubeconfig())
    }

    /// The transport of this context, through the real credential source (static
    /// credentials, token file or approved exec plugin) and hyper + rustls.
    pub fn transport(&self) -> Arc<dyn ApiTransport> {
        let approvals = Arc::new(MemoryApprovals::default());
        let source =
            credential_source(&self.spec, AuthOptions::new(approvals)).expect("credential source");
        let transport = HyperTransport::new(
            self.spec.target.clone(),
            source,
            TransportOptions::default(),
        )
        .expect("transport");
        Arc::new(transport)
    }
}

/// Panics unless `server` is `https://127.0.0.1:<port>`.
pub fn assert_local_server(server: &str) {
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

/// The events of `stream` until `done` holds for one of them (included), within
/// `limit`; panics on a timeout with the events seen.
pub async fn events_until(
    stream: &mut WatchStream,
    limit: Duration,
    mut done: impl FnMut(&WatchEvent) -> bool,
) -> Vec<WatchEvent> {
    let deadline = tokio::time::Instant::now() + limit;
    let mut seen = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, stream.next()).await {
            Ok(Some(event)) => {
                let stop = done(&event);
                seen.push(event);
                if stop {
                    return seen;
                }
            }
            Ok(None) => panic!("the watch ended: {}", summary(&seen)),
            Err(_) => panic!("timed out after {limit:?}: {}", summary(&seen)),
        }
    }
}

/// A short description of events (objects by name only).
pub fn summary(events: &[WatchEvent]) -> String {
    let names: Vec<String> = events.iter().map(describe).collect();
    names.join(", ")
}

/// One event, without its object body.
pub fn describe(event: &WatchEvent) -> String {
    match event {
        WatchEvent::InitStarted => "InitStarted".to_string(),
        WatchEvent::InitApplied(object) => format!("InitApplied({})", object_name(object.json())),
        WatchEvent::InitDone => "InitDone".to_string(),
        WatchEvent::Added(object) => format!("Added({})", object_name(object.json())),
        WatchEvent::Modified(object) => format!("Modified({})", object_name(object.json())),
        WatchEvent::Deleted(object) => format!("Deleted({})", object_name(object.json())),
        WatchEvent::Bookmark => "Bookmark".to_string(),
        WatchEvent::Heartbeat => "Heartbeat".to_string(),
        WatchEvent::Error(failure) => format!(
            "Error({} {:?}{})",
            failure.code,
            failure.http_status,
            if failure.permanent { " permanent" } else { "" }
        ),
    }
}

/// `metadata.name` of a raw object.
pub fn object_name(json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|value| value["metadata"]["name"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Standard base64 with padding (the leak scans look for the encoded witnesses too).
pub fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Every witness found in `text` (plain or base64).
pub fn witnesses_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for witness in WITNESSES {
        if text.contains(witness) {
            found.push(witness.to_string());
        }
        let encoded = base64(witness.as_bytes());
        let unpadded = encoded.trim_end_matches('=');
        if text.contains(unpadded) {
            found.push(format!("base64({witness})"));
        }
    }
    found
}

/// One request and the media type of its answer, as a [`RecordingTransport`] saw it.
#[derive(Debug, Clone)]
pub struct Exchange {
    pub method: String,
    pub path_and_query: String,
    pub accept: String,
    pub status: Option<u16>,
    pub content_type: String,
}

/// An [`ApiTransport`] that records the `Accept` header of each request and the
/// status and `Content-Type` of each answer (never a body, never another header).
pub struct RecordingTransport {
    inner: Arc<dyn ApiTransport>,
    exchanges: Arc<Mutex<Vec<Exchange>>>,
}

impl RecordingTransport {
    pub fn new(inner: Arc<dyn ApiTransport>) -> Self {
        RecordingTransport {
            inner,
            exchanges: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// The exchanges so far.
    pub fn exchanges(&self) -> Vec<Exchange> {
        self.exchanges
            .lock()
            .map(|exchanges| exchanges.clone())
            .unwrap_or_default()
    }
}

impl ApiTransport for RecordingTransport {
    fn send(&self, request: ApiRequest) -> BoxFuture<'_, Result<ApiResponse, TransportError>> {
        let header = |name: http::header::HeaderName| {
            request
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string()
        };
        let mut exchange = Exchange {
            method: request.method().to_string(),
            path_and_query: request
                .uri()
                .path_and_query()
                .map(|path| path.to_string())
                .unwrap_or_default(),
            accept: header(http::header::ACCEPT),
            status: None,
            content_type: String::new(),
        };
        let exchanges = Arc::clone(&self.exchanges);
        Box::pin(async move {
            let result = self.inner.send(request).await;
            if let Ok(response) = &result {
                exchange.status = Some(response.status().as_u16());
                exchange.content_type = response
                    .headers()
                    .get(http::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_string();
            }
            if let Ok(mut exchanges) = exchanges.lock() {
                exchanges.push(exchange);
            }
            result
        })
    }
}

/// A copy of the exec kubeconfig in `dir` whose plugin also appends a line to
/// `marker` each time it runs (`KD_IT_EXEC_MARKER`), so that a test can prove whether
/// it ran. The copy keeps the absolute paths of the CA, the plugin and the token file.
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
