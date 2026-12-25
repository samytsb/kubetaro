//! What the workloads ask for, beside what they used over 7 days (rules M11 to M18 of
//! `docs/behaviour.md`).
//!
//! - The page asks with [`crate::Command::AskSizing`], with the Prometheus the user picked for
//!   the context ([`PrometheusTarget`]). Without one there is no command and no request.
//! - The host answers with [`crate::Event::SizingUpdated`], again after each group of
//!   namespaces it read. Every number and every value proposed is worked out by the core.
//! - [`crate::Command::UnfoldSizing`] reads one workload, for the YAML to copy.
//!
//! The numbers stay in memory. They are never stored nor sent to the assistant.

use serde::{Deserialize, Serialize};

use crate::codes::{Code, Params};
use crate::key::ObjectKey;
use crate::time::UnixMillis;
use crate::usage::Resource;
use crate::usage_history::PrometheusTarget;

/// The days that are read.
pub const SIZING_DAYS: u32 = 7;

/// The fewest hours a container must have been seen for a value to be proposed: 5 days, which
/// always hold three working days.
pub const ENOUGH_HOURS: u32 = 5 * 24;

/// The kinds of workloads the page is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizedKind {
    /// A Deployment.
    Deployment,
    /// A StatefulSet.
    StatefulSet,
    /// A DaemonSet: one Pod per Node.
    DaemonSet,
}

impl SizedKind {
    /// Every kind.
    pub const ALL: [SizedKind; 3] = [
        SizedKind::Deployment,
        SizedKind::StatefulSet,
        SizedKind::DaemonSet,
    ];

    /// Its Kubernetes name.
    pub fn as_str(self) -> &'static str {
        match self {
            SizedKind::Deployment => "Deployment",
            SizedKind::StatefulSet => "StatefulSet",
            SizedKind::DaemonSet => "DaemonSet",
        }
    }

    /// Its name in the paths of the API server, in the group `apps`.
    pub fn plural(self) -> &'static str {
        match self {
            SizedKind::Deployment => "deployments",
            SizedKind::StatefulSet => "statefulsets",
            SizedKind::DaemonSet => "daemonsets",
        }
    }

    /// The kind named `name`, when the page is about it.
    pub fn of(name: &str) -> Option<SizedKind> {
        SizedKind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == name)
    }
}

/// Why a request or a limit should be raised, the worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizingReason {
    /// A container was killed for lack of memory.
    OutOfMemory,
    /// The memory reached 90 % of its limit.
    MemoryNearLimit,
    /// The memory went over what is asked for.
    MemoryOverRequest,
    /// No memory is asked for.
    NoMemoryRequest,
    /// The CPU is often at 90 % of its limit.
    CpuNearLimit,
    /// The CPU is often over what is asked for.
    CpuOverRequest,
    /// No CPU is asked for.
    NoCpuRequest,
}

impl SizingReason {
    /// Whether a container is about to be killed, or was.
    pub fn is_critical(self) -> bool {
        matches!(
            self,
            SizingReason::OutOfMemory | SizingReason::MemoryNearLimit
        )
    }

    /// What it is about.
    pub fn resource(self) -> Resource {
        match self {
            SizingReason::OutOfMemory
            | SizingReason::MemoryNearLimit
            | SizingReason::MemoryOverRequest
            | SizingReason::NoMemoryRequest => Resource::Memory,
            SizingReason::CpuNearLimit
            | SizingReason::CpuOverRequest
            | SizingReason::NoCpuRequest => Resource::Cpu,
        }
    }
}

/// The group of the page a workload is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizingVerdict {
    /// It may run short.
    Raise,
    /// It reserves more than it uses.
    Lower,
    /// Nothing to change.
    Fine,
    /// It was not seen long enough.
    Unseen,
    /// A VerticalPodAutoscaler looks after it.
    Autoscaled,
}

/// The CPU (thousandths of a core) or the memory (MiB) of a container or of a Pod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SizedAmount {
    /// What was used over the 7 days; `None`: not measured.
    pub used: Option<u32>,
    /// What is asked for.
    pub request: Option<u32>,
    /// Its limit.
    pub limit: Option<u32>,
    /// The request proposed, when it is another one.
    pub new_request: Option<u32>,
    /// The limit proposed, when it is another one.
    pub new_limit: Option<u32>,
}

impl SizedAmount {
    /// What would be asked for with the values proposed.
    pub fn request_after(&self) -> Option<u32> {
        self.new_request.or(self.request)
    }

    /// The limit with the values proposed.
    pub fn limit_after(&self) -> Option<u32> {
        self.new_limit.or(self.limit)
    }

    /// Whether a value is proposed.
    pub fn changes(&self) -> bool {
        self.new_request.is_some() || self.new_limit.is_some()
    }
}

/// One container of a workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerSizing {
    /// Its name.
    pub name: String,
    /// The hours it was seen, out of 168.
    pub hours: u32,
    /// Its CPU.
    pub cpu: SizedAmount,
    /// Its memory.
    pub memory: SizedAmount,
    /// When one of them was killed last for lack of memory, in the last 7 days.
    pub killed_at: Option<UnixMillis>,
    /// Why it should be raised, the worst first.
    pub reasons: Vec<SizingReason>,
}

impl ContainerSizing {
    /// The amount of `resource`.
    pub fn of(&self, resource: Resource) -> &SizedAmount {
        match resource {
            Resource::Cpu => &self.cpu,
            Resource::Memory => &self.memory,
        }
    }

    /// Whether it was seen long enough for a value to be proposed.
    pub fn is_known(&self) -> bool {
        self.hours >= ENOUGH_HOURS
    }

    /// Whether a value is proposed for it.
    pub fn changes(&self) -> bool {
        self.cpu.changes() || self.memory.changes()
    }
}

/// A HorizontalPodAutoscaler that adds Pods from a percentage of a request on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizingScaler {
    /// Its name.
    pub name: String,
    /// The request it looks at.
    pub resource: Resource,
    /// The container it looks at; `None`: the whole Pod.
    pub container: Option<String>,
    /// Its percentage.
    pub percent: u32,
    /// What a Pod uses when it adds Pods now; `None`: nothing is asked for, it cannot.
    pub from: Option<u32>,
    /// The same with the values proposed.
    pub after: Option<u32>,
}

/// One workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadSizing {
    /// The workload.
    pub key: ObjectKey,
    /// Its kind.
    pub kind: SizedKind,
    /// Its Pods that did not end.
    pub pods: u32,
    /// Its group.
    pub verdict: SizingVerdict,
    /// The CPU of one Pod.
    pub cpu: SizedAmount,
    /// The memory of one Pod.
    pub memory: SizedAmount,
    /// What the values proposed give back over all its Pods: thousandths of a core.
    pub spare_cpu: u64,
    /// The same in MiB.
    pub spare_memory: u64,
    /// Its containers, in the order of the Pod.
    pub containers: Vec<ContainerSizing>,
    /// The HorizontalPodAutoscaler metrics that look at a request.
    pub scalers: Vec<SizingScaler>,
    /// The VerticalPodAutoscaler that looks after it.
    pub vertical: Option<String>,
    /// Every request equals its limit now, and would not any more.
    pub loses_guaranteed: bool,
}

impl WorkloadSizing {
    /// The amount of `resource` for one Pod.
    pub fn of(&self, resource: Resource) -> &SizedAmount {
        match resource {
            Resource::Cpu => &self.cpu,
            Resource::Memory => &self.memory,
        }
    }

    /// Why it should be raised, and which container, the worst first.
    pub fn reasons(&self) -> Vec<(SizingReason, &ContainerSizing)> {
        let mut found: Vec<(SizingReason, &ContainerSizing)> = self
            .containers
            .iter()
            .flat_map(|container| {
                container
                    .reasons
                    .iter()
                    .map(move |reason| (*reason, container))
            })
            .collect();
        found.sort_by_key(|(reason, _)| *reason);
        found
    }

    /// The most hours one of its containers was seen.
    pub fn hours(&self) -> u32 {
        self.containers
            .iter()
            .map(|container| container.hours)
            .max()
            .unwrap_or(0)
    }

    /// Whether a value is proposed for one of its containers.
    pub fn changes(&self) -> bool {
        self.containers.iter().any(ContainerSizing::changes)
    }
}

/// The groups of a reading that runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizingProgress {
    /// Those that were answered.
    pub done: u32,
    /// Those of this reading.
    pub total: u32,
}

/// Why the reading of the Prometheus is not whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizingFailure {
    /// `usage_history.*`, or the code of a connection that failed.
    pub code: Code,
    /// Its parameters: the Service, the `kubectl auth can-i` command of a 403.
    #[serde(default)]
    pub params: Params,
}

/// The workloads of a namespace that were not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizingUnread {
    /// The namespace.
    pub namespace: String,
    /// Its workloads.
    pub workloads: u32,
}

/// One line of the YAML to copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizingLine {
    /// Its text, without the end of the line.
    pub text: String,
    /// It has a value proposed.
    pub changed: bool,
}

/// Why the workload of an unfolded row could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizingUnreadable {
    /// The account may not read it (403).
    Forbidden,
    /// It does not exist any more (404).
    Gone,
    /// Anything else.
    Failed,
}

/// The unfolded workload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizingOpen {
    /// The workload.
    pub key: ObjectKey,
    /// It is being read: the rest is not known yet.
    pub reading: bool,
    /// The YAML of the containers that change; empty when none does.
    pub yaml: Vec<SizingLine>,
    /// The containers its Pods have and it does not: they were added as the Pods were made.
    pub added: Vec<String>,
    /// Argo CD manages it.
    pub argo_cd: bool,
    /// Why it could not be read. There is no YAML then: the page cannot know what else it
    /// asks for.
    pub failed: Option<SizingUnreadable>,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizingReport {
    /// The Prometheus that was asked.
    pub target: PrometheusTarget,
    /// The reading that runs.
    pub reading: Option<SizingProgress>,
    /// When the first group was answered; `None` before.
    pub read_at: Option<UnixMillis>,
    /// Why the last reading stopped, or left a group aside.
    pub failed: Option<SizingFailure>,
    /// The autoscalers that could not be listed (`access.*`).
    pub gaps: Vec<SizingFailure>,
    /// What was not read, namespace by namespace.
    pub unread: Vec<SizingUnread>,
    /// The CPU all the Nodes offer (thousandths of a core), when it is known.
    pub offered_cpu: Option<u64>,
    /// The memory all the Nodes offer (MiB), when it is known.
    pub offered_memory: Option<u64>,
    /// The workloads read: those to raise, the worst first, then those to lower, the largest
    /// share of the cluster first, then the others by name.
    pub workloads: Vec<WorkloadSizing>,
    /// The unfolded one.
    pub open: Option<SizingOpen>,
}

/// Thousandths of a core as Kubernetes writes them: `250m`, `2`.
pub fn cpu_quantity(milli: u32) -> String {
    if milli > 0 && milli.is_multiple_of(1_000) {
        (milli / 1_000).to_string()
    } else {
        format!("{milli}m")
    }
}

/// MiB as Kubernetes writes them: `768Mi`, `2Gi`.
pub fn memory_quantity(mib: u32) -> String {
    if mib > 0 && mib.is_multiple_of(1_024) {
        format!("{}Gi", mib / 1_024)
    } else {
        format!("{mib}Mi")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quantity_is_written_as_people_write_it() {
        for (milli, text) in [(10, "10m"), (250, "250m"), (1_000, "1"), (1_500, "1500m")] {
            assert_eq!(cpu_quantity(milli), text);
        }
        for (mib, text) in [
            (32, "32Mi"),
            (768, "768Mi"),
            (1_024, "1Gi"),
            (1_280, "1280Mi"),
        ] {
            assert_eq!(memory_quantity(mib), text);
        }
        assert_eq!(cpu_quantity(0), "0m");
        assert_eq!(memory_quantity(0), "0Mi");
    }

    #[test]
    fn five_days_of_seven_hold_three_working_days() {
        assert_eq!(ENOUGH_HOURS, 120);
        const { assert!(ENOUGH_HOURS < SIZING_DAYS * 24) };
    }
}
