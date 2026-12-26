//! The periodic readings of the overview on the `kd-io` thread: one tokio task per
//! connected session ([`kd_core::overview::run_probes`]), sharing the LIST scheduler of
//! the watches; each outcome goes to the engine thread as [`EngineInput::Overview`].
//! The Argo CD and cert-manager readings run only once discovery of the same session
//! found their CRD ([`ServedCrds`], set by the generic browser's discovery). The end of
//! the session aborts the task; the next session starts a new one.
//!
//! The readings of metrics-server ([`kd_core::usage::run_usage`]) are another task of the
//! session, with the same rules: they start once discovery said that the cluster serves
//! them, or when a slow look finds them later, and go to the engine thread as
//! [`EngineInput::Usage`].

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Sender;
use kd_core::identity::CanICheck;
use kd_core::live::ApiTransport;
use kd_core::overview::{ProbePacing, ServedCrds, run_probes};
use kd_core::usage::{MetricsServed, UsagePacing, run_usage};
use kd_core::watch::ListScheduler;
use tokio::sync::watch;
use tokio::task::AbortHandle;

use super::EngineInput;

/// Starts the readings, one every `every` (`None`: no readings); the CRD readings only
/// while `served` says the cluster serves them.
pub(super) fn start_probes(
    transport: Arc<dyn ApiTransport>,
    scheduler: Arc<ListScheduler>,
    every: Option<Duration>,
    served: ServedCrds,
    inputs: Sender<EngineInput>,
) -> Option<AbortHandle> {
    let every = every?;
    let task = tokio::spawn(run_probes(
        transport,
        scheduler,
        ProbePacing::every(every),
        served,
        move |outcome| {
            let _ = inputs.send(EngineInput::Overview(outcome));
        },
    ));
    Some(task.abort_handle())
}

/// Starts the readings of metrics-server, one every `every` (`None`: no readings). When the
/// Pods of the whole cluster are refused, those of `namespaces` are read.
pub(super) fn start_usage(
    transport: Arc<dyn ApiTransport>,
    scheduler: Arc<ListScheduler>,
    every: Option<Duration>,
    served: watch::Receiver<MetricsServed>,
    namespaces: watch::Receiver<Vec<String>>,
    inputs: Sender<EngineInput>,
) -> Option<AbortHandle> {
    let every = every?;
    let task = tokio::spawn(run_usage(
        transport,
        scheduler,
        UsagePacing { every },
        served,
        namespaces,
        move |reading| {
            let _ = inputs.send(EngineInput::Usage(reading));
        },
    ));
    Some(task.abort_handle())
}

/// The `kubectl auth can-i list <resource> --all-namespaces [--context=<context>]`
/// command of a refused reading: the probes list cluster-wide, so the check is
/// cluster-wide too ([`CanICheck::command_line`] quotes the values).
pub(crate) fn can_i_list_all_namespaces(resource: &str, context: Option<&str>) -> Option<String> {
    CanICheck {
        verb: "list".to_string(),
        resource: resource.to_string(),
        namespace: None,
    }
    .command_line(context)
}

/// Serves the overview readings of a small cluster on `server` (tests and the UI
/// testkit): 3 nodes in 2 zones (one `NotReady`, all with room for 8 Pods), 2 Deployments (one with 2 unavailable replicas
/// in `payments`), 2 claims (one pending), 3 Services, 3 Endpoints (2 ready), and a
/// count of 4 for every other kind (`limit=1` and `remainingItemCount`).
#[cfg(any(test, feature = "testkit"))]
pub(crate) fn serve_overview_probes(server: &kd_core::live::fake::FakeApiServer) {
    use kd_core::decode_meta::METADATA_MEDIA_TYPE;
    use kd_core::live::fake::{FakeResponse, RouteMatch};
    use kd_core::overview::Probe;
    use serde_json::{Value, json};

    let table = |columns: &[&str], rows: Vec<(Option<&str>, &str, Vec<Value>)>| -> String {
        let columns: Vec<Value> = columns
            .iter()
            .map(|name| json!({"name": name, "type": "string", "format": "", "priority": 0}))
            .collect();
        let rows: Vec<Value> = rows
            .into_iter()
            .map(|(namespace, name, cells)| {
                json!({"cells": cells, "object": {"kind": "PartialObjectMetadata",
                    "apiVersion": "meta.k8s.io/v1",
                    "metadata": {"name": name, "namespace": namespace}}})
            })
            .collect();
        json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
            "metadata": {"resourceVersion": "100"},
            "columnDefinitions": columns, "rows": rows})
        .to_string()
    };
    let text = |value: &str| json!(value);
    let tables = [
        (
            Probe::Nodes,
            table(
                &["Name", "Status", "Roles", "Age", "Version"],
                vec![
                    (
                        None,
                        "node-a",
                        vec![
                            text("node-a"),
                            text("Ready"),
                            text("<none>"),
                            text("5d"),
                            text("v1.33.1"),
                        ],
                    ),
                    (
                        None,
                        "node-b",
                        vec![
                            text("node-b"),
                            text("Ready"),
                            text("<none>"),
                            text("5d"),
                            text("v1.33.1"),
                        ],
                    ),
                    (
                        None,
                        "node-c",
                        vec![
                            text("node-c"),
                            text("NotReady"),
                            text("<none>"),
                            text("5d"),
                            text("v1.33.1"),
                        ],
                    ),
                ],
            ),
        ),
        (
            Probe::Deployments,
            table(
                &["Name", "Ready", "Up-to-date", "Available", "Age"],
                vec![
                    (
                        Some("payments"),
                        "api",
                        vec![text("api"), text("1/3"), json!(3), json!(1), text("2d")],
                    ),
                    (
                        Some("payments"),
                        "web",
                        vec![text("web"), text("2/2"), json!(2), json!(2), text("2d")],
                    ),
                ],
            ),
        ),
        (
            Probe::PersistentVolumeClaims,
            table(
                &["Name", "Status", "Volume", "Capacity"],
                vec![
                    (
                        Some("payments"),
                        "data",
                        vec![text("data"), text("Bound"), text("pv-1"), text("1Gi")],
                    ),
                    (
                        Some("batch"),
                        "scratch",
                        vec![text("scratch"), text("Pending"), text(""), text("")],
                    ),
                ],
            ),
        ),
        (
            Probe::Services,
            table(
                &["Name", "Type", "Cluster-IP"],
                vec![
                    (
                        Some("payments"),
                        "api",
                        vec![text("api"), text("ClusterIP"), text("10.0.0.1")],
                    ),
                    (
                        Some("payments"),
                        "web",
                        vec![text("web"), text("LoadBalancer"), text("10.0.0.2")],
                    ),
                    (
                        Some("default"),
                        "kubernetes",
                        vec![text("kubernetes"), text("ClusterIP"), text("10.0.0.3")],
                    ),
                ],
            ),
        ),
        (
            Probe::Endpoints,
            table(
                &["Name", "Endpoints", "Age"],
                vec![
                    (
                        Some("payments"),
                        "api",
                        vec![text("api"), text("<none>"), text("2d")],
                    ),
                    (
                        Some("payments"),
                        "web",
                        vec![text("web"), text("10.1.0.4:80"), text("2d")],
                    ),
                    (
                        Some("default"),
                        "kubernetes",
                        vec![text("kubernetes"), text("10.0.0.3:443"), text("5d")],
                    ),
                ],
            ),
        ),
    ];
    // The full turn of the Nodes, registered first: routes match in order.
    let full_node = |name: &str, status: &str, zone: &str, day: u8| {
        json!({"cells": [name, status, "<none>", "5d", "v1.33.1"],
            "object": {"kind": "Node", "apiVersion": "v1",
                "metadata": {"name": name, "labels": {"topology.kubernetes.io/zone": zone},
                    "creationTimestamp": format!("2025-10-0{day}T00:00:00Z")},
                "status": {"allocatable": {"pods": "8", "cpu": "3920m", "memory": "16Gi"}}}})
    };
    let columns: Vec<Value> = ["Name", "Status", "Roles", "Age", "Version"]
        .iter()
        .map(|name| json!({"name": name, "type": "string", "format": "", "priority": 0}))
        .collect();
    let full_nodes = json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
    "metadata": {"resourceVersion": "100"}, "columnDefinitions": columns,
    "rows": [
        full_node("node-a", "Ready", "zone-1", 1),
        full_node("node-b", "Ready", "zone-1", 2),
        full_node("node-c", "NotReady", "zone-2", 3),
    ]})
    .to_string();
    server.always(
        RouteMatch::get(Probe::Nodes.collection()).query("includeObject", "Object"),
        FakeResponse::json(200, &full_nodes),
    );
    for (probe, body) in tables {
        server.always(
            RouteMatch::get(probe.collection()).query("limit", "500"),
            FakeResponse::json(200, &body),
        );
    }
    let count = json!({"kind": "PartialObjectMetadataList", "apiVersion": "meta.k8s.io/v1",
        "metadata": {"resourceVersion": "100", "continue": "next", "remainingItemCount": 3},
        "items": [{"metadata": {"name": "first"}}]})
    .to_string();
    for probe in Probe::ALL.into_iter().filter(|probe| !probe.reads_table()) {
        server.always(
            RouteMatch::get(probe.collection()).query("limit", "1"),
            FakeResponse::json(200, &count).content_type(METADATA_MEDIA_TYPE),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::can_i_list_all_namespaces;

    #[test]
    fn a_refused_reading_gives_a_cluster_wide_check_of_its_context() {
        assert_eq!(
            can_i_list_all_namespaces("nodes", Some("prod-eu-west")).as_deref(),
            Some("kubectl auth can-i list nodes --all-namespaces --context=prod-eu-west")
        );
        assert_eq!(
            can_i_list_all_namespaces("deployments.apps", None).as_deref(),
            Some("kubectl auth can-i list deployments.apps --all-namespaces")
        );
        // A context name is quoted for the shell; a control character gives no command.
        assert_eq!(
            can_i_list_all_namespaces("nodes", Some("it's prod")).as_deref(),
            Some("kubectl auth can-i list nodes --all-namespaces --context='it'\\''s prod'")
        );
        assert_eq!(can_i_list_all_namespaces("nodes", Some("a\nrm -rf")), None);
    }
}
