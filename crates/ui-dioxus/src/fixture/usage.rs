//! What metrics-server would have measured for the other fixtures: a reading every thirty
//! seconds since the app opened, with a hole where it did not answer ([`measure`]).

use std::collections::HashMap;
use std::sync::Arc;

use kd_api::fleet::FleetSnapshot;
use kd_api::usage::{
    Amount, ContainerUsage, Meter, Meters, Usage, UsagePoint, UsageSnapshot, UsageState,
    WorkloadKey,
};
use kd_api::{Kind, ObjectKey};

use super::{DETAIL_APP_CONTAINER, NOW, detail_pod};
use crate::source::Fixture;

/// The time between two readings.
const EVERY: i64 = 30_000;

/// The readings made since the app opened.
const READINGS: usize = 86;

/// The readings that failed: the hole of the curves.
const HOLE: std::ops::Range<usize> = 30..37;

/// CPU, then memory: used, asked for, limit.
type Numbers = [Option<u32>; 3];

/// What the containers of [`detail_pod`] use, ask for and may take.
const DETAIL: [(&str, Numbers, Numbers); 2] = [
    (
        "envoy",
        [Some(18), Some(50), None],
        [Some(41), Some(64), Some(128)],
    ),
    (
        DETAIL_APP_CONTAINER,
        [Some(212), Some(250), Some(1_000)],
        [Some(486), Some(384), Some(512)],
    ),
];

fn meters(cpu: Numbers, memory: Numbers) -> Meters {
    let meter = |[used, request, limit]: Numbers| Meter {
        used,
        request,
        limit,
    };
    Meters {
        cpu: meter(cpu),
        memory: meter(memory),
    }
}

/// What the container `name` of [`detail_pod`] asks for and may take, before any reading.
pub fn asked(name: &str) -> Meters {
    DETAIL
        .iter()
        .find(|(container, ..)| *container == name)
        .map_or_else(Meters::default, |(_, cpu, memory)| {
            meters(*cpu, *memory).with_used(None)
        })
}

/// The numbers of a Pod of the list, by its place: small ones, big ones, one without a
/// limit, one that asks for nothing, one near its memory limit.
fn pod_meters(index: usize) -> Meters {
    const LINES: [(Numbers, Numbers); 6] = [
        (
            [Some(120), Some(100), Some(500)],
            [Some(214), Some(256), Some(512)],
        ),
        (
            [Some(34), Some(250), Some(1_000)],
            [Some(497), Some(256), Some(512)],
        ),
        (
            [Some(1_460), Some(1_000), None],
            [Some(3_180), Some(4_096), Some(6_144)],
        ),
        ([Some(3), None, None], [Some(28), None, None]),
        (
            [Some(8), Some(500), Some(500)],
            [Some(96), Some(1_024), Some(1_024)],
        ),
        (
            [Some(71), Some(100), None],
            [Some(143), Some(128), Some(256)],
        ),
    ];
    let (cpu, memory) = LINES[index % LINES.len()];
    meters(cpu, memory)
}

/// The curve that ends at `now`: it sways around it, and climbs to it for the memory.
fn points(now: Amount, seed: usize) -> Arc<[UsagePoint]> {
    (0..READINGS)
        .filter(|index| !HOLE.contains(index))
        .map(|index| {
            let left = (READINGS - 1 - index) as f64;
            let phase = seed as f64 * 1.7;
            let sway = |wave: f64| ((left / wave + phase).sin() - phase.sin()) * 0.5;
            let burst = if (index + seed * 7).is_multiple_of(23) && left > 0.0 {
                0.6
            } else {
                0.0
            };
            let cpu = 1.0 + 0.28 * sway(5.0) + 0.16 * sway(1.7) + burst;
            let memory = 1.0 - 0.35 * (left / READINGS as f64) + 0.03 * sway(4.0);
            UsagePoint {
                at: NOW - 9_000 - (READINGS - 1 - index) as i64 * EVERY,
                used: Amount {
                    cpu_milli: (f64::from(now.cpu_milli) * cpu.max(0.1)) as u32,
                    memory_mib: (f64::from(now.memory_mib) * memory.max(0.1)) as u32,
                },
            }
        })
        .collect()
}

fn usage(meters: Meters, seed: usize) -> Usage {
    let now = Amount {
        cpu_milli: meters.cpu.used.unwrap_or_default(),
        memory_mib: meters.memory.used.unwrap_or_default(),
    };
    Usage {
        meters,
        points: points(now, seed),
        containers: Vec::new(),
        pods: 0,
    }
}

fn detail_usage() -> Usage {
    let containers = DETAIL.map(|(name, cpu, memory)| ContainerUsage {
        name: name.into(),
        meters: meters(cpu, memory),
    });
    // One container has no CPU limit: the Pod has none.
    let sum = meters(
        [Some(230), Some(300), None],
        [Some(527), Some(448), Some(640)],
    );
    Usage {
        containers: containers.into(),
        ..usage(sum, 3)
    }
}

/// Gives `fixture` the readings of its Pods, of its Nodes and of the workload `workload`
/// (namespace, kind, name). A Pod that waits and a Node that is down have none.
pub fn measure(fixture: &mut Fixture, workload: Option<(&str, &str, &str)>) {
    let mut pods: HashMap<ObjectKey, Arc<Usage>> = HashMap::new();
    let mut table = (*fixture.pods).clone();
    let rows: Vec<_> = table.rows.iter().cloned().collect();
    for (index, mut row) in rows.into_iter().enumerate() {
        let runs = row.node.is_some() && row.ready.ready > 0;
        row.meters = pod_meters(index);
        if runs {
            pods.insert(row.key.clone(), Arc::new(usage(row.meters, index)));
        } else {
            row.meters = row.meters.with_used(None);
        }
        table.rows.set_mut(index, row);
    }
    fixture.pods = Arc::new(table);
    pods.insert(detail_pod(), Arc::new(detail_usage()));

    let mut nodes: HashMap<Arc<str>, Arc<Usage>> = fleet_nodes(&fixture.fleet.load());
    let mut view = (*fixture.kind_view).clone();
    if view.kind == Some(kd_api::resources::ResourceId::of("", "nodes")) {
        let rows: Vec<_> = view.table.rows.iter().cloned().collect();
        for (index, mut row) in rows.into_iter().enumerate() {
            let busy = index as u32;
            row.meters = meters(
                [Some(1_240 + 2_310 * busy), Some(6_400), Some(15_890)],
                [Some(58_100 - 9_400 * busy), Some(31_000), Some(60_920)],
            );
            if row.key.name.ends_with("-3") {
                row.meters = row.meters.with_used(None);
            } else {
                nodes.insert(
                    row.key.name.as_str().into(),
                    Arc::new(usage(row.meters, index)),
                );
            }
            view.table.rows.set_mut(index, row);
        }
        fixture.kind_view = Arc::new(view);
    }

    let workloads = workload
        .map(|(namespace, kind, name)| {
            let sum = meters(
                [Some(342), Some(3_000), Some(6_000)],
                [Some(1_190), Some(1_536), Some(3_072)],
            );
            let key = WorkloadKey {
                namespace: namespace.into(),
                kind: kind.into(),
                name: name.into(),
            };
            let usage = Usage {
                pods: 3,
                ..usage(sum, 5)
            };
            (key, Arc::new(usage))
        })
        .into_iter()
        .collect();
    let first = NOW - 9_000 - (READINGS as i64 - 1) * EVERY;
    fixture.usage = Arc::new(UsageSnapshot {
        revision: READINGS as u32,
        pods_state: UsageState::Ready,
        nodes_state: UsageState::Ready,
        at: Some(NOW - 9_000),
        since: Some(first),
        every: EVERY,
        pods,
        nodes,
        workloads,
    });
}

/// The readings of the Nodes of the Overview that are up.
fn fleet_nodes(fleet: &FleetSnapshot) -> HashMap<Arc<str>, Arc<Usage>> {
    fleet
        .seats
        .iter()
        .flatten()
        .filter(|node| node.ready == Some(true))
        .enumerate()
        .map(|(index, node)| {
            let asked = node.requested.unwrap_or_default();
            let numbers = |asked: u32, share: f64, offered: Option<u32>| {
                [
                    Some((f64::from(asked) * share) as u32),
                    Some(asked),
                    offered,
                ]
            };
            let meters = meters(
                numbers(asked.cpu_milli, 0.36, node.allocatable.cpu_milli),
                numbers(asked.memory_mib, 0.71, node.allocatable.memory_mib),
            );
            (Arc::clone(&node.name), Arc::new(usage(meters, index)))
        })
        .collect()
}

/// A cluster where the readings of metrics-server ended in `state`.
pub fn unmeasured(fixture: &mut Fixture, state: UsageState) {
    fixture.usage = Arc::new(UsageSnapshot {
        revision: 1,
        pods_state: state,
        nodes_state: state,
        ..UsageSnapshot::default()
    });
}

/// The key of a Node.
pub fn node_key(name: &str) -> ObjectKey {
    ObjectKey::cluster(
        Kind::Resource(kd_api::resources::ResourceId::of("", "nodes")),
        name,
    )
}
