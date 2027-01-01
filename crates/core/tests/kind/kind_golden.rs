//! The golden Status against a real `kubectl get pods`, on the kind cluster `kd-it`.
//!
//! - **Golden Pods.** `tests/kind/it.sh load` creates every Pod of
//!   `tests/fixtures/pods/status/` in `kd-it-golden`, bound to a Node without kubelet,
//!   and writes the status of its fixture through the status subresource. The API
//!   server prints them for `kubectl get pods` (server-side printing, the printer of
//!   Kubernetes 1.37). Three columns are compared three ways: the server's print, the
//!   core's `display_status` of the same object read through the real transport, and
//!   `golden.txt`.
//! - **Kubelet Pods.** The Pods of `kd-it-app` and `kd-it-other` carry real kubelet
//!   states (CreateContainerConfigError, ErrImagePull or ImagePullBackOff,
//!   ErrImageNeverPull, Running): the core must print what kubectl prints.
//!
//! Opt-in: `KD_IT_KIND=1` after `tests/kind/it.sh up` and `load` (see `kind_support`).

use std::collections::BTreeMap;
use std::time::Duration;

use crate::common;
use crate::kind_support;
use crate::kind_support::{KindCluster, NS_APP, NS_GOLDEN, NS_OTHER, kubectl};
use kd_core::decode_pod::decode_pod;
use kd_core::live::ApiTransport;
use kd_core::model::{Interner, display_status};

/// READY, STATUS and RESTARTS of one Pod.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Columns {
    ready: String,
    status: String,
    restarts: String,
}

/// The rows of `kubectl get pods -n <namespace> --no-headers` (the RESTARTS column may
/// end with "(5m ago)", which is left out).
fn kubectl_rows(namespace: &str) -> BTreeMap<String, Columns> {
    let output = kubectl(&["get", "pods", "-n", namespace, "--no-headers"]);
    let mut rows = BTreeMap::new();
    for line in output.lines() {
        let columns: Vec<&str> = line.split_whitespace().collect();
        if let [name, ready, status, restarts, ..] = columns.as_slice() {
            rows.insert(
                (*name).to_string(),
                Columns {
                    ready: (*ready).to_string(),
                    status: (*status).to_string(),
                    restarts: (*restarts).to_string(),
                },
            );
        }
    }
    rows
}

/// The rows the core computes for the Pods of `namespace`, read through the real
/// transport (a plain LIST, decoded with `decode_pod`).
async fn core_rows(transport: &dyn ApiTransport, namespace: &str) -> BTreeMap<String, Columns> {
    let request = http::Request::get(format!("/api/v1/namespaces/{namespace}/pods?limit=500"))
        .header(http::header::ACCEPT, "application/json")
        .body(Vec::new())
        .expect("request");
    let response = transport.send(request).await.expect("answer");
    assert_eq!(response.status(), 200);
    let body = response
        .into_body()
        .collect_limited(64 * 1024 * 1024)
        .await
        .expect("body");
    let list: serde_json::Value = serde_json::from_slice(&body).expect("PodList");
    let mut interner = Interner::new();
    let mut rows = BTreeMap::new();
    for item in list["items"].as_array().expect("items") {
        let pod = decode_pod(&item.to_string(), &mut interner).expect("the Pod decodes");
        let status = display_status(&pod);
        rows.insert(
            pod.meta.name.as_str().to_string(),
            Columns {
                ready: format!("{}/{}", status.ready.ready, status.ready.total),
                status: status.status,
                restarts: status.restarts.to_string(),
            },
        );
    }
    rows
}

/// The rows of `golden.txt`.
fn golden_rows() -> BTreeMap<String, Columns> {
    let text = common::read_fixture("pods/status/golden.txt");
    let mut rows = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("NAME") {
            continue;
        }
        if let [name, ready, status, restarts] =
            line.split_whitespace().collect::<Vec<_>>().as_slice()
        {
            rows.insert(
                (*name).to_string(),
                Columns {
                    ready: (*ready).to_string(),
                    status: (*status).to_string(),
                    restarts: (*restarts).to_string(),
                },
            );
        }
    }
    rows
}

/// The differences between two sets of rows, one line per Pod.
fn differences(
    left_name: &str,
    left: &BTreeMap<String, Columns>,
    right_name: &str,
    right: &BTreeMap<String, Columns>,
) -> Vec<String> {
    let mut lines = Vec::new();
    for (name, left_row) in left {
        match right.get(name) {
            Some(right_row) if right_row == left_row => {}
            Some(right_row) => {
                lines.push(format!(
                    "{name}: {left_name} {left_row:?}, {right_name} {right_row:?}"
                ));
            }
            None => lines.push(format!("{name}: missing from {right_name}")),
        }
    }
    for name in right.keys().filter(|name| !left.contains_key(*name)) {
        lines.push(format!("{name}: missing from {left_name}"));
    }
    lines
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn golden_status_matches_the_real_kubectl() {
    if !kind_support::enabled("golden_status_matches_the_real_kubectl") {
        return;
    }
    let transport = KindCluster::admin().transport();
    let golden = golden_rows();
    let printed = kubectl_rows(NS_GOLDEN);
    let mut computed = core_rows(&*transport, NS_GOLDEN).await;
    // The one word that differs from kubectl: a Pod that is being deleted and has ended.
    let ended = computed.get_mut("terminating-succeeded").expect("its row");
    assert_eq!(ended.status, "Terminating");
    ended.status = "Completed".to_string();
    assert_eq!(printed.len(), golden.len(), "every golden Pod was loaded");
    let server_vs_golden = differences("kubectl 1.37", &printed, "golden.txt", &golden);
    let core_vs_server = differences("core", &computed, "kubectl 1.37", &printed);
    if !server_vs_golden.is_empty() {
        eprintln!(
            "golden.txt differs from the real server:\n{}",
            server_vs_golden.join("\n")
        );
    }
    assert!(
        core_vs_server.is_empty() && server_vs_golden.is_empty(),
        "\ncore vs server:\n{}\nserver vs golden.txt:\n{}",
        core_vs_server.join("\n"),
        server_vs_golden.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_kubelet_states_print_like_kubectl() {
    if !kind_support::enabled("real_kubelet_states_print_like_kubectl") {
        return;
    }
    let transport = KindCluster::admin().transport();
    for namespace in [NS_APP, NS_OTHER] {
        // ErrImagePull and ImagePullBackOff alternate: compare again until both reads
        // see the same state (at most five times).
        let mut last = Vec::new();
        for _ in 0..5 {
            let printed = kubectl_rows(namespace);
            let computed = core_rows(&*transport, namespace).await;
            last = differences("core", &computed, "kubectl", &printed);
            if last.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        assert!(last.is_empty(), "{namespace}:\n{}", last.join("\n"));
    }
    let printed = kubectl_rows(NS_APP);
    for (name, expected) in [
        ("api-s1", "CreateContainerConfigError"),
        ("api-s2", "CreateContainerConfigError"),
        ("api-s3", "CreateContainerConfigError"),
        ("never-pull", "ErrImageNeverPull"),
        ("running", "Running"),
    ] {
        assert_eq!(printed[name].status, expected, "{name}");
    }
    assert!(
        ["ErrImagePull", "ImagePullBackOff"].contains(&printed["image-pull"].status.as_str()),
        "{:?}",
        printed["image-pull"]
    );
}
