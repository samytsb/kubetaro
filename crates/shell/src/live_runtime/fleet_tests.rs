//! The Nodes and the Pods of the Overview in a live session ([`kd_api::fleet`]) over an
//! in-process fake cluster: the Nodes reading and the Pod watch give the seats and the
//! counts; a refusal of the Nodes gives the Nodes of the Pods; nothing is published while
//! nobody looks.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kd_api::fleet::{
    FleetSnapshot, NodeAllocatable, NodeSource, NodesUnread, PodCoverage, PodTrouble,
};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::{Value, json};

use super::protected_tests::CONTEXT;
use super::tests::{Fixture, STEP, pods_cluster, start_live};
use crate::live::LiveHost;

/// Four Pods: two on `node-a` (one restarts in a loop), one on `node-c`, one that waits.
fn pods() -> Vec<Value> {
    let pod = |name: &str, node: Option<&str>, day: u8, status: Value| {
        json!({
            "metadata": {
                "name": name,
                "namespace": "payments",
                "uid": format!("00000000-0000-0000-0000-00000000000{day}"),
                "resourceVersion": "1",
                "creationTimestamp": format!("2025-10-0{day}T00:00:00Z"),
            },
            "spec": {"nodeName": node, "containers": [{"name": "app", "image": "app:1",
                "resources": {"requests": {"cpu": "500m", "memory": "512Mi"}}}]},
            "status": status,
        })
    };
    let running = json!({"phase": "Running"});
    let looping = json!({"phase": "Running",
        "conditions": [{"type": "Ready", "status": "False",
            "lastTransitionTime": "2025-10-08T00:00:00Z"}],
        "containerStatuses": [{"name": "app", "ready": false, "restartCount": 7,
            "image": "app:1", "imageID": "",
            "state": {"waiting": {"reason": "CrashLoopBackOff"}}}]});
    vec![
        pod("web", Some("node-a"), 5, running.clone()),
        pod("api", Some("node-a"), 4, looping),
        pod("db", Some("node-c"), 6, running),
        pod("waits", None, 7, json!({"phase": "Pending"})),
    ]
}

/// The first snapshot for which `ready` holds.
fn wait_fleet(host: &LiveHost, ready: impl Fn(&FleetSnapshot) -> bool) -> Arc<FleetSnapshot> {
    let cell = host.fleet();
    let deadline = Instant::now() + STEP;
    loop {
        let fleet = cell.load();
        if ready(&fleet) {
            return fleet;
        }
        assert!(Instant::now() < deadline, "no such snapshot: {fleet:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn nodes(fleet: &FleetSnapshot) -> Vec<Option<&str>> {
    fleet
        .seats
        .iter()
        .map(|seat| seat.as_ref().map(|node| &*node.name))
        .collect()
}

#[test]
fn a_live_session_places_its_nodes_and_counts_its_pods() {
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &pods());
    let mut config = fixture.config(Some(CONTEXT));
    config.tuning.overview_probe_every = Some(Duration::from_millis(20));
    let host = start_live(config, &server);
    assert!(
        host.wait_for(STEP, |status| status.object_count(kd_api::Kind::Pod) == 4),
        "{:?}",
        host.status()
    );
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(host.fleet().load().epoch, 0, "nobody looks yet");

    host.fleet().set_wanted(true);
    let fleet = wait_fleet(&host, |fleet| {
        let mut nodes = fleet.seats.iter().flatten();
        fleet.epoch > 0 && nodes.any(|node| node.requested.is_some())
    });
    assert!(matches!(
        fleet.source,
        NodeSource::Read {
            truncated: false,
            ..
        }
    ));
    assert_eq!(fleet.coverage, PodCoverage::All);
    assert_eq!(
        nodes(&fleet),
        [Some("node-a"), Some("node-b"), Some("node-c"), None]
    );
    let zones: Vec<_> = fleet
        .zones
        .iter()
        .map(|zone| (&*zone.name, zone.nodes, zone.failing))
        .collect();
    assert_eq!(zones, [("zone-1", 2, 1), ("zone-2", 1, 0)]);
    let node_a = fleet.seats[0].as_ref().expect("node-a");
    assert_eq!((node_a.pods, node_a.failing), (2, 1));
    assert_eq!(node_a.allocatable.pods, Some(8));
    let requested = node_a.requested.expect("every Pod is known");
    assert_eq!((requested.cpu_milli, requested.memory_mib), (1_000, 1_024));
    assert_eq!(node_a.allocatable.cpu_milli, Some(3_920));
    let node_c = fleet.seats[2].as_ref().expect("node-c");
    assert_eq!((node_c.ready, node_c.not_ready_since), (Some(false), None));
    assert_eq!(node_c.pods, 1);
    let unwell: Vec<_> = fleet
        .unwell
        .iter()
        .map(|pod| (pod.trouble, pod.seat, pod.since))
        .collect();
    assert_eq!(
        unwell,
        [
            // The one that waits has no Node: it waits since it was made.
            (PodTrouble::Pending, None, Some(1_759_795_200_000)),
            (PodTrouble::CrashLoop, Some(0), Some(1_759_881_600_000)),
        ]
    );
    let namespace = &fleet.namespaces[0];
    assert_eq!(
        (namespace.crash, namespace.pending, namespace.total),
        (1, 1, 4)
    );
    assert_eq!(fleet.counts.total(), 4, "{:?}", fleet.counts);
    assert_eq!((fleet.counts.failing(), fleet.counts.pending), (1, 1));
    // One reading of the Nodes, one path: no other request for the seats.
    let asked = server.requests_to("/api/v1/nodes");
    assert!(!asked.is_empty());
    for request in &asked {
        assert_eq!(
            request.query_value("includeObject").as_deref(),
            Some("Object")
        );
        assert_eq!(request.query_value("limit").as_deref(), Some("500"));
    }
    host.shutdown().expect("live host stops");
}

#[test]
fn nodes_that_are_refused_are_seen_by_their_pods() {
    let fixture = Fixture::new();
    let server = pods_cluster("dev", &pods());
    for (key, value) in [("includeObject", "Object"), ("limit", "500")] {
        server.always(
            RouteMatch::get("/api/v1/nodes").query(key, value),
            FakeResponse::kube_status(403, "Forbidden", "nodes is forbidden"),
        );
    }
    let mut config = fixture.config(Some(CONTEXT));
    config.tuning.overview_probe_every = Some(Duration::from_millis(20));
    let host = start_live(config, &server);
    host.fleet().set_wanted(true);
    let fleet = wait_fleet(&host, |fleet| fleet.epoch > 0 && fleet.counts.total() == 4);
    assert_eq!(
        fleet.source,
        NodeSource::SeenByPods {
            why: NodesUnread::Forbidden
        }
    );
    assert_eq!(nodes(&fleet), [Some("node-a"), Some("node-c")]);
    assert!(!fleet.zoned);
    for node in fleet.seats.iter().flatten() {
        assert_eq!((node.ready, node.requested), (None, None));
        assert_eq!(node.allocatable, NodeAllocatable::default());
    }
    host.shutdown().expect("live host stops");
}
