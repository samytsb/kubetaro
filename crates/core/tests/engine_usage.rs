//! What the Pods use, in the engine: a reading of metrics-server and the list of the Pods come
//! in any order.

mod common;
mod engine_support;

use std::sync::Arc;
use std::time::Duration;

use kd_api::usage::{Amount, Meter, WorkloadKey};
use kd_api::{Kind, ObjectKey};
use kd_core::model::{Delta, DeltaOp};
use kd_core::usage::{MeasuredPod, UsageRead, UsageReading};
use serde_json::json;

use engine_support::{PodState, memory_engine, pod, session_start};

/// What a Pod asks for and may take is in the Pod: it does not wait for the reading after the
/// one that came before the list.
#[test]
fn a_reading_before_the_list_of_the_pods_shows_their_requests_with_the_list() {
    let (mut engine, handles) = memory_engine(64);
    let mut now = session_start();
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
    for (seq, op, object) in [
        (1, DeltaOp::InitStarted, None),
        (2, DeltaOp::InitApplied, Some(web)),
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
