//! The workloads the app holds ([`inventory`]), the groups of namespaces they are read in
//! ([`groups`]), and what comes of each ([`weigh`]). Pure.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use kd_api::sizing::{
    ContainerSizing, SIZING_DAYS, SizedAmount, SizedKind, SizingReason, SizingScaler,
    SizingVerdict, WorkloadSizing,
};
use kd_api::time::DurationMillis;
use kd_api::usage::Resource;
use kd_api::{Kind, ObjectKey, ResourceId, UnixMillis};

use super::query::owner_of;
use super::read::Measures;
use super::rule::advise;
use super::scalers::{Scalers, aims_of};
use crate::model::pod::{ContainerResources, ContainerState, ContainerStatus, PodRequests};
use crate::model::{Pod, State};
use crate::usage::workloads_of;

/// The most running containers of a group.
pub const GROUP_CONTAINERS: usize = 300;

/// The most namespaces of a group.
pub const GROUP_NAMESPACES: usize = 40;

/// The most letters of the names of a group: they go in the address of the request.
const GROUP_LETTERS: usize = 1_500;

/// The least a workload gives back over all its Pods to be worth a line: thousandths of a core.
const LEAST_SPARE_CPU: u64 = 50;

/// The same in MiB.
const LEAST_SPARE_MEMORY: u64 = 64;

const WINDOW_MS: DurationMillis = SIZING_DAYS as DurationMillis * 24 * 60 * 60_000;

/// What a container of the Pod is for the scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// It runs with the others.
    Running,
    /// An init container that stays (a sidecar).
    Sidecar,
    /// It ends before the others start.
    Init,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HeldContainer {
    name: String,
    role: Role,
    resources: ContainerResources,
}

/// A workload, from its Pods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// Its namespace.
    pub namespace: String,
    /// Its kind.
    pub kind: SizedKind,
    /// Its name.
    pub name: String,
    /// Its Pods that did not end.
    pub pods: u32,
    /// The containers of the newest one, the init containers first.
    containers: Vec<HeldContainer>,
    /// The labels its Pods have in the queries.
    owners: BTreeSet<String>,
    /// When a container was killed last for lack of memory.
    killed: HashMap<String, UnixMillis>,
}

impl Held {
    /// Its key.
    pub fn key(&self) -> ObjectKey {
        ObjectKey {
            kind: Kind::Resource(ResourceId::of("apps", self.kind.plural())),
            namespace: Some(self.namespace.clone()),
            name: self.name.clone(),
        }
    }

    /// Its containers that run.
    fn running(&self) -> impl Iterator<Item = &HeldContainer> {
        self.containers
            .iter()
            .filter(|container| container.role != Role::Init)
    }

    /// What the scheduler reserves for one Pod when each container that runs asks for what
    /// `of` says: the larger of those that run together, and of each init container with the
    /// sidecars started before it.
    fn reserved(&self, of: impl Fn(&HeldContainer) -> PodRequests) -> PodRequests {
        let mut running = PodRequests::default();
        let mut sidecars = PodRequests::default();
        let mut starting = PodRequests::default();
        for container in &self.containers {
            let own = of(container);
            match container.role {
                Role::Running => running = add(running, own),
                Role::Sidecar => {
                    running = add(running, own);
                    sidecars = add(sidecars, own);
                    starting = larger(starting, sidecars);
                }
                Role::Init => starting = larger(starting, add(sidecars, own)),
            }
        }
        larger(running, starting)
    }
}

fn add(first: PodRequests, second: PodRequests) -> PodRequests {
    PodRequests {
        cpu_milli: first.cpu_milli.saturating_add(second.cpu_milli),
        memory_mib: first.memory_mib.saturating_add(second.memory_mib),
    }
}

fn larger(first: PodRequests, second: PodRequests) -> PodRequests {
    PodRequests {
        cpu_milli: first.cpu_milli.max(second.cpu_milli),
        memory_mib: first.memory_mib.max(second.memory_mib),
    }
}

fn asked(resources: &ContainerResources) -> PodRequests {
    PodRequests {
        cpu_milli: resources.cpu_request.unwrap_or(0),
        memory_mib: resources.memory_request.unwrap_or(0),
    }
}

/// A workload being gathered, with the birth and the name of the newest of its Pods seen so far.
struct Gathered {
    held: Held,
    newest: (UnixMillis, String),
}

/// The Deployments, StatefulSets and DaemonSets behind the Pods of `state`, in the order of
/// their namespaces and names.
pub fn inventory(state: &State, now: UnixMillis) -> Vec<Held> {
    let mut found: BTreeMap<(String, SizedKind, String), Gathered> = BTreeMap::new();
    for pod in state.pods.values() {
        if pod.has_ended() {
            continue;
        }
        let Some((namespace, kind, name)) = workloads_of(pod).iter().find_map(|workload| {
            let kind = SizedKind::of(&workload.kind)?;
            Some((
                workload.namespace.to_string(),
                kind,
                workload.name.to_string(),
            ))
        }) else {
            continue;
        };
        let born = (pod.meta.created_at, pod.meta.name.to_string());
        let Gathered { held, newest } = found
            .entry((namespace.clone(), kind, name.clone()))
            .or_insert_with(|| Gathered {
                held: Held {
                    owners: BTreeSet::from([usual_owner(kind, &name)]),
                    namespace,
                    kind,
                    name,
                    pods: 0,
                    containers: Vec::new(),
                    killed: HashMap::new(),
                },
                newest: (UnixMillis::MIN, String::new()),
            });
        held.pods = held.pods.saturating_add(1);
        held.owners.extend(owner_of(pod.meta.name.as_str()));
        note_killed(&mut held.killed, pod, now);
        if born > *newest {
            held.containers = containers_of(pod);
            *newest = born;
        }
    }
    found.into_values().map(|gathered| gathered.held).collect()
}

/// The label of the Pods of a workload whose name is not too long for them.
fn usual_owner(kind: SizedKind, name: &str) -> String {
    let mark = match kind {
        SizedKind::Deployment => "r",
        SizedKind::StatefulSet => "s",
        SizedKind::DaemonSet => "d",
    };
    format!("{mark}/{name}")
}

fn containers_of(pod: &Pod) -> Vec<HeldContainer> {
    let init = pod.init_containers.iter().map(|container| {
        let role = if container.is_restartable_init() {
            Role::Sidecar
        } else {
            Role::Init
        };
        (container, role)
    });
    let running = pod
        .containers
        .iter()
        .map(|container| (container, Role::Running));
    init.chain(running)
        .map(|(container, role)| HeldContainer {
            name: container.name.to_string(),
            role,
            resources: container.resources,
        })
        .collect()
}

/// Notes the containers of `pod` killed for lack of memory in the last 7 days.
fn note_killed(killed: &mut HashMap<String, UnixMillis>, pod: &Pod, now: UnixMillis) {
    const REASON: &str = "OOMKilled";
    let when = |status: &ContainerStatus| -> Option<UnixMillis> {
        // It ended and was not started again yet: it is still down now.
        if let ContainerState::Terminated {
            reason: Some(reason),
            ..
        } = &status.state
            && reason.as_str() == REASON
        {
            return Some(now);
        }
        let last = status.last_terminated.as_ref()?;
        (last.reason.as_deref() == Some(REASON)).then_some(last.finished_at?)
    };
    for status in pod
        .container_statuses
        .iter()
        .chain(&pod.init_container_statuses)
    {
        if let Some(at) = when(status).filter(|at| now - at < WINDOW_MS) {
            let last = killed.entry(status.name.to_string()).or_insert(at);
            *last = at.max(*last);
        }
    }
}

/// The groups of namespaces to read, those that reserve the most first. `wanted` says which.
pub fn groups(held: &[Held], wanted: impl Fn(&str) -> bool) -> Vec<Vec<String>> {
    #[derive(Default)]
    struct Weight {
        containers: usize,
        cpu: u64,
        memory: u64,
    }
    let mut weights: BTreeMap<&str, Weight> = BTreeMap::new();
    for workload in held.iter().filter(|held| wanted(&held.namespace)) {
        let weight = weights.entry(&workload.namespace).or_default();
        let pods = u64::from(workload.pods);
        let reserved = workload.reserved(|container| asked(&container.resources));
        weight.containers += workload.running().count() * workload.pods as usize;
        weight.cpu += u64::from(reserved.cpu_milli) * pods;
        weight.memory += u64::from(reserved.memory_mib) * pods;
    }
    let mut ordered: Vec<(&str, Weight)> = weights.into_iter().collect();
    // A core counts as 4 GiB, what the machines of the clouds usually have for one.
    ordered.sort_by_key(|(name, weight)| {
        (
            std::cmp::Reverse(weight.cpu.saturating_mul(4_096) / 1_000 + weight.memory),
            *name,
        )
    });
    let mut groups: Vec<Vec<String>> = Vec::new();
    let (mut containers, mut letters) = (0, 0);
    for (name, weight) in ordered {
        let full = groups.last().is_none_or(|group| {
            group.len() >= GROUP_NAMESPACES
                || containers + weight.containers > GROUP_CONTAINERS
                || letters + name.len() > GROUP_LETTERS
        });
        if full {
            groups.push(Vec::new());
            (containers, letters) = (0, 0);
        }
        containers += weight.containers;
        letters += name.len();
        if let Some(group) = groups.last_mut() {
            group.push(name.to_string());
        }
    }
    groups
}

/// The labels that several workloads of a namespace share for a container of the same name:
/// their numbers cannot be told apart.
fn shared(held: &[Held]) -> BTreeSet<(&str, &str, &str)> {
    let mut seen = BTreeSet::new();
    let mut twice = BTreeSet::new();
    for workload in held {
        for owner in &workload.owners {
            for container in workload.running() {
                let label = (
                    workload.namespace.as_str(),
                    owner.as_str(),
                    container.name.as_str(),
                );
                if !seen.insert(label) {
                    twice.insert(label);
                }
            }
        }
    }
    twice
}

/// What comes of the workloads of `held` whose namespace was read, in the order of the page:
/// `offered` is what the Nodes offer, for the share of the cluster each one gives back.
pub fn weigh(
    held: &[Held],
    measures: &Measures,
    scalers: &Scalers,
    offered: Option<(u64, u64)>,
) -> Vec<WorkloadSizing> {
    let twice = shared(held);
    let mut rows: Vec<WorkloadSizing> = held
        .iter()
        .filter(|workload| measures.has(&workload.namespace))
        .map(|workload| {
            weigh_one(workload, scalers, |container| {
                let clear = workload.owners.iter().all(|owner| {
                    !twice.contains(&(workload.namespace.as_str(), owner.as_str(), container))
                });
                if clear {
                    measures.of(&workload.namespace, &workload.owners, container)
                } else {
                    super::rule::Used::default()
                }
            })
        })
        .collect();
    rows.sort_by(|first, second| {
        place(first, offered)
            .cmp(&place(second, offered))
            .then_with(|| first.key.name.cmp(&second.key.name))
            .then_with(|| first.key.namespace.cmp(&second.key.namespace))
            .then_with(|| first.kind.cmp(&second.kind))
    });
    rows
}

/// Where a row stands: its group, then what makes it matter in it.
fn place(row: &WorkloadSizing, offered: Option<(u64, u64)>) -> (u8, u64) {
    match row.verdict {
        SizingVerdict::Raise => {
            let worst = row
                .containers
                .iter()
                .flat_map(|container| &container.reasons);
            (0, worst.min().map_or(u64::MAX, |reason| *reason as u64))
        }
        SizingVerdict::Lower => {
            // In thousandths of what the Nodes offer; without it, a core counts as 4 GiB.
            let share = match offered {
                Some((cpu, memory)) if cpu > 0 && memory > 0 => {
                    row.spare_cpu.saturating_mul(1_000_000) / cpu
                        + row.spare_memory.saturating_mul(1_000_000) / memory
                }
                _ => row.spare_cpu.saturating_mul(4_096) / 1_000 + row.spare_memory,
            };
            (1, u64::MAX - share)
        }
        SizingVerdict::Fine => (2, 0),
        SizingVerdict::Unseen => (3, 0),
        SizingVerdict::Autoscaled => (4, 0),
    }
}

fn weigh_one(
    held: &Held,
    scalers: &Scalers,
    used: impl Fn(&str) -> super::rule::Used,
) -> WorkloadSizing {
    let aims = scalers.aims_at(&held.namespace, held.kind, &held.name);
    let vertical = scalers
        .vertical_of(&held.namespace, held.kind, &held.name)
        .cloned();
    let mut containers: Vec<ContainerSizing> = held
        .running()
        .map(|container| {
            let used = used(&container.name);
            let killed_at = held.killed.get(&container.name).copied();
            let advice = advise(
                &container.resources,
                &used,
                killed_at.is_some(),
                aims_of(aims, &container.name),
                vertical.is_none(),
            );
            ContainerSizing {
                name: container.name.clone(),
                // A container that has numbers was seen, if only for a few minutes.
                hours: (used.hours).max(u32::from(used.cpu_milli.or(used.memory_mib).is_some())),
                cpu: advice.cpu,
                memory: advice.memory,
                killed_at,
                reasons: advice.reasons,
            }
        })
        .collect();

    let has = |found: fn(&SizingReason) -> bool| {
        containers
            .iter()
            .any(|container| container.reasons.iter().any(found))
    };
    let critical = has(|reason| reason.is_critical());
    let raise = containers
        .iter()
        .any(|container| container.is_known() && !container.reasons.is_empty());
    let known = containers.iter().any(ContainerSizing::is_known);
    let (mut spare_cpu, mut spare_memory) = spare(held, &containers);
    let verdict = if vertical.is_some() {
        SizingVerdict::Autoscaled
    } else if critical || raise {
        SizingVerdict::Raise
    } else if !known {
        SizingVerdict::Unseen
    } else if spare_cpu >= LEAST_SPARE_CPU || spare_memory >= LEAST_SPARE_MEMORY {
        SizingVerdict::Lower
    } else {
        SizingVerdict::Fine
    };
    if verdict == SizingVerdict::Fine {
        // Too little to be worth a change: the page proposes none.
        for container in &mut containers {
            for amount in [&mut container.cpu, &mut container.memory] {
                (amount.new_request, amount.new_limit) = (None, None);
            }
        }
        (spare_cpu, spare_memory) = (0, 0);
    }
    WorkloadSizing {
        key: held.key(),
        kind: held.kind,
        pods: held.pods,
        verdict,
        cpu: added_up(&containers, Resource::Cpu),
        memory: added_up(&containers, Resource::Memory),
        spare_cpu,
        spare_memory,
        scalers: aims
            .iter()
            .filter_map(|aim| scaler(aim, &containers))
            .collect(),
        vertical,
        loses_guaranteed: is_guaranteed(held, &containers, false)
            && !is_guaranteed(held, &containers, true),
        containers,
    }
}

/// What the values proposed give back over all the Pods: the CPU, then the memory.
fn spare(held: &Held, containers: &[ContainerSizing]) -> (u64, u64) {
    let before = held.reserved(|container| asked(&container.resources));
    let after = held.reserved(|container| {
        let proposed = containers
            .iter()
            .find(|sized| container.role != Role::Init && sized.name == container.name);
        match proposed {
            Some(sized) => PodRequests {
                cpu_milli: sized.cpu.request_after().unwrap_or(0),
                memory_mib: sized.memory.request_after().unwrap_or(0),
            },
            None => asked(&container.resources),
        }
    });
    let pods = u64::from(held.pods);
    let less = |before: u32, after: u32| u64::from(before.saturating_sub(after)) * pods;
    (
        less(before.cpu_milli, after.cpu_milli),
        less(before.memory_mib, after.memory_mib),
    )
}

/// One Pod: the sum of its containers. It has a limit when each of them has one.
fn added_up(containers: &[ContainerSizing], resource: Resource) -> SizedAmount {
    let sum = |of: fn(&SizedAmount) -> Option<u32>| {
        containers
            .iter()
            .filter_map(|container| of(container.of(resource)))
            .reduce(u32::saturating_add)
    };
    let whole = |of: fn(&SizedAmount) -> Option<u32>| {
        let limits: Option<Vec<u32>> = containers
            .iter()
            .map(|container| of(container.of(resource)))
            .collect();
        limits.and_then(|limits| limits.into_iter().reduce(u32::saturating_add))
    };
    let (request, after) = (sum(|own| own.request), sum(SizedAmount::request_after));
    let (limit, limit_after) = (whole(|own| own.limit), whole(SizedAmount::limit_after));
    SizedAmount {
        used: sum(|own| own.used),
        request,
        limit,
        new_request: after.filter(|_| after != request),
        new_limit: limit_after.filter(|_| limit_after != limit),
    }
}

/// From what use on a scaler adds Pods, now and with the values proposed.
fn scaler(aim: &super::scalers::Aim, containers: &[ContainerSizing]) -> Option<SizingScaler> {
    let looked_at = |container: &&ContainerSizing| {
        aim.container
            .as_deref()
            .is_none_or(|named| named == container.name)
    };
    // It cannot work when one of the containers asks for nothing.
    let threshold = |of: fn(&SizedAmount) -> Option<u32>| {
        let asked: Option<Vec<u32>> = containers
            .iter()
            .filter(looked_at)
            .map(|container| of(container.of(aim.resource)))
            .collect();
        let sum: u64 = asked?.into_iter().map(u64::from).sum();
        (sum > 0).then(|| {
            u32::try_from(sum.saturating_mul(u64::from(aim.percent)) / 100).unwrap_or(u32::MAX)
        })
    };
    containers.iter().find(looked_at)?;
    Some(SizingScaler {
        name: aim.name.clone(),
        resource: aim.resource,
        container: aim.container.clone(),
        percent: aim.percent,
        from: threshold(|own| own.request),
        after: threshold(SizedAmount::request_after),
    })
}

/// Whether every container has a CPU and a memory, each with its request equal to its limit.
/// `after`: with the values proposed.
fn is_guaranteed(held: &Held, containers: &[ContainerSizing], after: bool) -> bool {
    let equal = |amount: &SizedAmount| {
        let (request, limit) = if after {
            (amount.request_after(), amount.limit_after())
        } else {
            (amount.request, amount.limit)
        };
        request.is_some() && request == limit
    };
    let init = held
        .containers
        .iter()
        .filter(|container| container.role == Role::Init)
        .all(|container| {
            let own = &container.resources;
            own.cpu_request.is_some()
                && own.cpu_request == own.cpu_limit
                && own.memory_request.is_some()
                && own.memory_request == own.memory_limit
        });
    init && !containers.is_empty()
        && containers
            .iter()
            .all(|container| equal(&container.cpu) && equal(&container.memory))
}
