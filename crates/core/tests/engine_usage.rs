//! What the Pods use, in the engine: a reading of metrics-server and the list of the Pods come
//! in any order.

mod common;
mod engine_support;

use std::sync::Arc;
use std::time::Duration;

use kd_api::fleet::NodeAllocatable;
use kd_api::overview::NodeCounts;
use kd_api::usage::{Amount, Meter, WorkloadKey};
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_core::engine::Engine;
use kd_core::model::{Delta, DeltaOp};
use kd_core::overview::{NodeFacts, NodeRow, Probe, ProbeOutcome, ProbeResult, ProbeValue};
use kd_core::usage::{MeasuredNode, MeasuredPod, UsageRead, UsageReading};
use serde_json::{Value, json};

use engine_support::{PodState, memory_engine, pod, session_start};

/// The whole list of the Pods, from `now`: it holds `pod` alone.
fn list_of(engine: &mut Engine, pod: Value, mut now: UnixMillis) -> UnixMillis {
    for (seq, op, object) in [
        (1, DeltaOp::InitStarted, None),
        (2, DeltaOp::InitApplied, Some(pod)),
        (3, DeltaOp::InitDone, None),
    ] {
        now += 10;
        let delta = Delta {
            seq,
            at_ms: now,
            kind: Kind::Pod,
            namespace: None,
            op,
            object: object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON")),
            error: None,
        };
        engine.apply_delta(&delta, now);
    }
    now
}

/// What a Pod asks for and may take is in the Pod: it does not wait for the reading after the
/// one that came before the list.
#[test]
fn a_reading_before_the_list_of_the_pods_shows_their_requests_with_the_list() {
    let (mut engine, handles) = memory_engine(64);
    let now = session_start();
    let used = Amount {
        cpu_milli: 2,
        memory_mib: 2,
    };
    let reading = UsageReading {
        at: now,
        every: Duration::from_secs(30),
        nodes: UsageRead::Forbidden,
        pods: UsageRead::Read(vec![MeasuredPod {
            namespace: "shop".to_string(),
            name: "web-7f9-0".to_string(),
            containers: vec![("app".to_string(), used)],
        }]),
    };
    engine.apply_usage_reading(&reading);
    let revision = engine.usage_revision();

    let mut web = pod("shop", "web-7f9-0", Some("web-7f9"), 0, PodState::Running);
    web["spec"]["containers"][0]["resources"] = json!({
        "requests": {"cpu": "10m", "memory": "16Mi"},
        "limits": {"memory": "32Mi"},
    });
    list_of(&mut engine, web, now);

    let usage = handles.usage.load();
    let web = &usage.pods[&ObjectKey::namespaced(Kind::Pod, "shop", "web-7f9-0")];
    let replica_set = &usage.workloads[&WorkloadKey {
        namespace: Arc::from("shop"),
        kind: Arc::from("ReplicaSet"),
        name: Arc::from("web-7f9"),
    }];
    let memory = Meter {
        used: Some(2),
        request: Some(16),
        limit: Some(32),
    };
    for (what, meters) in [
        ("the Pod", &web.meters),
        ("its container", &web.containers[0].meters),
        ("its workload", &replica_set.meters),
    ] {
        assert_eq!(meters.memory, memory, "{what}");
        assert_eq!(meters.cpu.request, Some(10), "{what}");
    }
    assert_ne!(engine.usage_revision(), revision, "the window is told");
}

/// A new size that waits is not the one the container runs with: at its real limit it is not idle.
#[test]
fn a_pod_at_its_limit_stays_near_it_while_its_new_size_waits() {
    let (mut engine, handles) = memory_engine(64);
    let now = session_start();
    engine.apply_usage_reading(&UsageReading {
        at: now,
        every: Duration::from_secs(30),
        nodes: UsageRead::Forbidden,
        pods: UsageRead::Read(vec![MeasuredPod {
            namespace: "shop".to_string(),
            name: "load".to_string(),
            containers: vec![(
                "app".to_string(),
                Amount {
                    cpu_milli: 101,
                    memory_mib: 1,
                },
            )],
        }]),
    });
    let mut load = pod("shop", "load", None, 0, PodState::Running);
    let size = |cpu: &str| json!({"requests": {"cpu": cpu}, "limits": {"cpu": cpu}});
    load["spec"]["containers"][0]["resources"] = size("4");
    load["status"]["containerStatuses"][0]["resources"] = size("100m");
    load["status"]["conditions"] =
        json!([{"type": "PodResizePending", "status": "True", "reason": "Deferred"}]);
    list_of(&mut engine, load, now);

    let usage = handles.usage.load();
    let load = &usage.pods[&ObjectKey::namespaced(Kind::Pod, "shop", "load")];
    for (what, meters) in [
        ("the Pod", &load.meters),
        ("its container", &load.containers[0].meters),
    ] {
        assert_eq!(meters.cpu.limit, Some(100), "{what}");
        assert!(meters.cpu.is_near_limit(), "{what}");
    }
}

/// What a Node offers comes from the list of the Nodes, and what is asked of it from the whole
/// list of the Pods: neither waits for the reading after the one that came before them.
#[test]
fn a_reading_before_the_nodes_and_the_pods_shows_the_room_of_a_node_with_them() {
    let (mut engine, _handles) = memory_engine(64);
    let mut now = session_start();
    let mut web = pod("shop", "web-7f9-0", Some("web-7f9"), 0, PodState::Running);
    web["spec"]["nodeName"] = json!("node-1");
    web["spec"]["containers"][0]["resources"] = json!({"requests": {"memory": "16Mi"}});
    engine.apply_usage_reading(&UsageReading {
        at: now,
        every: Duration::from_secs(30),
        nodes: UsageRead::Read(vec![MeasuredNode {
            name: "node-1".to_string(),
            used: Amount {
                cpu_milli: 200,
                memory_mib: 900,
            },
        }]),
        pods: UsageRead::Forbidden,
    });
    let memory = |engine: &Engine| {
        let meters = engine.node_meters();
        assert_eq!(meters.len(), 1);
        meters[0].1.memory
    };
    let used = Meter {
        used: Some(900),
        request: None,
        limit: None,
    };
    engine.tick(now);
    assert_eq!(memory(&engine), used);

    engine.apply_overview_reading(&ProbeOutcome {
        probe: Probe::Nodes,
        at: now,
        result: ProbeResult::Ready {
            value: ProbeValue::Nodes {
                counts: NodeCounts {
                    ready: 1,
                    ..NodeCounts::default()
                },
                rows: vec![NodeRow {
                    name: "node-1".to_string(),
                    ready: true,
                    cordoned: false,
                    facts: Some(NodeFacts {
                        allocatable: NodeAllocatable {
                            memory_mib: Some(4_096),
                            ..NodeAllocatable::default()
                        },
                        ..NodeFacts::default()
                    }),
                }],
            },
            truncated: false,
        },
    });
    let revision = engine.usage_revision();
    engine.tick(now);
    let offered = Meter {
        limit: Some(4_096),
        ..used
    };
    assert_eq!(memory(&engine), offered, "with the Nodes");
    assert_ne!(engine.usage_revision(), revision, "the window is told");

    now = list_of(&mut engine, web, now);
    engine.tick(now);
    let asked = Meter {
        request: Some(16),
        ..offered
    };
    assert_eq!(memory(&engine), asked, "with the Pods");
    let revision = engine.usage_revision();
    engine.tick(now + 250);
    assert_eq!(engine.usage_revision(), revision, "nothing more to add up");
}
