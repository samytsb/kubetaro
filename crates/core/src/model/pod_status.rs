//! The Status column of `kubectl get pods`.
//!
//! This follows the `printPod` logic of kubectl 1.28 and later
//! (`k8s.io/kubernetes/pkg/printers/internalversion`): init containers first, then
//! regular containers from last to first, then deletion. One case differs: a Pod that is being
//! deleted and whose containers have ended is `Terminating` here, where kubectl prints the word
//! of the container. Shared by the table (rows) and the chain (sibling group counts), which
//! must not depend on the Pod decoder.

use kd_api::UnixMillis;
use kd_api::rows::{ReadyCount, Severity};

use super::pod::{ContainerState, ContainerStatus, Pod, PodPhase};

/// What `kubectl get pods` shows for a Pod, plus the severity used by the default sort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodDisplayStatus {
    /// The Status column (`Running`, `Init:1/2`, `CrashLoopBackOff`, `Terminating`).
    pub status: String,
    /// The Ready column.
    pub ready: ReadyCount,
    /// The Restarts column.
    pub restarts: u32,
    /// Time of the last restart, the `(5m ago)` part of the Restarts column. `None` when
    /// kubectl prints no date, always when `restarts` is 0.
    pub last_restart_at: Option<UnixMillis>,
    /// Severity derived from the status and the phase (see [`pod_severity`]).
    pub severity: Severity,
}

/// Computes the Status, Ready and Restarts columns of a Pod.
pub fn display_status(pod: &Pod) -> PodDisplayStatus {
    let mut counters = Counters::new(pod);
    let mut status = initial_reason(pod);

    let init_reason = init_containers_reason(pod, &mut counters);
    let initializing = init_reason.is_some();
    if let Some(reason) = init_reason {
        status = reason;
    }

    let initialized = pod
        .condition("Initialized")
        .is_some_and(|condition| condition.is_true("Initialized"));
    if !initializing || initialized {
        // Once the Pod is initialized, kubectl counts the restarts of the sidecars only:
        // the restarts of init containers that already completed are left out.
        counters.restarts = counters.sidecar_restarts;
        if let Some(reason) = containers_reason(pod, &mut counters) {
            status = reason;
        }
        if status == "Completed" && counters.has_running {
            status = if pod.is_ready() {
                "Running"
            } else {
                "NotReady"
            }
            .to_string();
        }
    }

    if pod.meta.deleted_at.is_some() {
        let is_lost = pod.reason.as_deref() == Some("NodeLost");
        status = if is_lost { "Unknown" } else { "Terminating" }.to_string();
    }

    let ready = ReadyCount {
        ready: counters.ready,
        total: counters.total,
    };
    let restarts = counters.restarts.count;
    PodDisplayStatus {
        severity: pod_severity(&status, ready, pod.phase.as_ref()),
        status,
        ready,
        restarts,
        // kubectl prints a date only next to a non-zero restart count.
        last_restart_at: counters.restarts.last_at.filter(|_| restarts > 0),
    }
}

/// Running totals while kubectl reads the container statuses of a Pod.
struct Counters {
    /// Containers counted as ready (regular containers and started sidecars).
    ready: u32,
    /// Regular containers plus sidecars.
    total: u32,
    /// Restarts of every container read so far.
    restarts: RestartTally,
    /// Restarts of the sidecars (restartable init containers) read so far.
    sidecar_restarts: RestartTally,
    /// Whether a regular container is running and ready.
    has_running: bool,
}

impl Counters {
    fn new(pod: &Pod) -> Self {
        let sidecars = pod
            .init_containers
            .iter()
            .filter(|container| container.is_restartable_init())
            .count();
        Counters {
            ready: 0,
            total: count_u32(pod.containers.len() + sidecars),
            restarts: RestartTally::default(),
            sidecar_restarts: RestartTally::default(),
            has_running: false,
        }
    }
}

/// A restart count and the time of the latest restart, summed over several containers.
#[derive(Debug, Clone, Copy, Default)]
struct RestartTally {
    /// Sum of `restartCount`.
    count: u32,
    /// Latest `lastState.terminated.finishedAt`.
    last_at: Option<UnixMillis>,
}

impl RestartTally {
    /// Adds the restarts of one container.
    fn add(&mut self, status: &ContainerStatus) {
        self.count = self.count.saturating_add(status.restart_count);
        let finished_at = status
            .last_terminated
            .as_ref()
            .and_then(|last| last.finished_at);
        if let Some(finished_at) = finished_at {
            let is_later = self.last_at.is_none_or(|known| finished_at > known);
            if is_later {
                self.last_at = Some(finished_at);
            }
        }
    }
}

fn count_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn initial_reason(pod: &Pod) -> String {
    let mut reason = match &pod.phase {
        Some(phase) => phase.as_str().to_string(),
        None => String::new(),
    };
    if let Some(pod_reason) = pod.reason.as_ref().filter(|text| !text.is_empty()) {
        reason = pod_reason.to_string();
    }
    let gated = pod
        .condition("PodScheduled")
        .is_some_and(|condition| condition.reason.as_deref() == Some("SchedulingGated"));
    if gated {
        reason = "SchedulingGated".to_string();
    }
    reason
}

/// Whether the init container of `status` is a sidecar (`restartPolicy: Always`).
fn is_sidecar(pod: &Pod, status: &ContainerStatus) -> bool {
    pod.init_containers
        .iter()
        .find(|spec| spec.name == status.name)
        .is_some_and(|spec| spec.is_restartable_init())
}

/// The reason given by the first init container that is not done, if any.
///
/// Init containers are read in order and kubectl stops at the first one that is not done:
/// the restarts of the following ones are not counted.
fn init_containers_reason(pod: &Pod, counters: &mut Counters) -> Option<String> {
    let init_count = pod.init_containers.len();
    for (index, status) in pod.init_container_statuses.iter().enumerate() {
        let sidecar = is_sidecar(pod, status);
        counters.restarts.add(status);
        if sidecar {
            counters.sidecar_restarts.add(status);
        }
        // Same order as the `switch` of kubectl: a container that exited with 0 is done,
        // even when it is a sidecar.
        if exited_with_zero(status) {
            continue;
        }
        if sidecar && status.started == Some(true) {
            if status.ready {
                counters.ready += 1;
            }
            continue;
        }
        return Some(init_container_not_done_reason(status, index, init_count));
    }
    None
}

/// Whether the container is terminated with exit code 0.
fn exited_with_zero(status: &ContainerStatus) -> bool {
    matches!(
        status.state,
        ContainerState::Terminated { exit_code: 0, .. }
    )
}

/// The Status given by an init container that is not done: `Init:<reason>`,
/// `Init:Signal:N`, `Init:ExitCode:N` or `Init:<index>/<count>`.
fn init_container_not_done_reason(
    status: &ContainerStatus,
    index: usize,
    init_count: usize,
) -> String {
    match &status.state {
        ContainerState::Terminated {
            reason,
            exit_code,
            signal,
        } => match reason.as_deref() {
            Some(reason) if !reason.is_empty() => format!("Init:{reason}"),
            _ if *signal != 0 => format!("Init:Signal:{signal}"),
            _ => format!("Init:ExitCode:{exit_code}"),
        },
        ContainerState::Waiting {
            reason: Some(reason),
            ..
        } if !reason.is_empty() && reason.as_str() != "PodInitializing" => {
            format!("Init:{reason}")
        }
        _ => format!("Init:{index}/{init_count}"),
    }
}

/// The reason given by the regular containers, read from last to first so that the
/// first container wins, as in kubectl.
fn containers_reason(pod: &Pod, counters: &mut Counters) -> Option<String> {
    let mut reason = None;
    for status in pod.container_statuses.iter().rev() {
        counters.restarts.add(status);
        match &status.state {
            ContainerState::Waiting {
                reason: Some(waiting),
                ..
            } if !waiting.is_empty() => reason = Some(waiting.to_string()),
            ContainerState::Terminated {
                reason: Some(terminated),
                ..
            } if !terminated.is_empty() => reason = Some(terminated.to_string()),
            ContainerState::Terminated {
                exit_code, signal, ..
            } => {
                reason = Some(if *signal != 0 {
                    format!("Signal:{signal}")
                } else {
                    format!("ExitCode:{exit_code}")
                });
            }
            ContainerState::Running if status.ready => {
                counters.has_running = true;
                counters.ready += 1;
            }
            _ => {}
        }
    }
    reason
}

/// Status values (without their `Init:` prefix) that name a failure. Values starting
/// with `OutOf` (`OutOfcpu`, `OutOfmemory`, `OutOfpods`), `ExitCode:` or `Signal:` are
/// failures too.
const FAILING_REASONS: &[&str] = &[
    // Waiting reasons of the kubelet.
    "CrashLoopBackOff",
    "CreateContainerConfigError",
    "CreateContainerError",
    "RunContainerError",
    "PreCreateHookError",
    "PreStartHookError",
    "PostStartHookError",
    "PreStopHookError",
    "ImagePullBackOff",
    "ErrImagePull",
    "InvalidImageName",
    "ErrImageNeverPull",
    "ImageInspectError",
    "RegistryUnavailable",
    "SignatureValidationFailed",
    // Terminated reasons of a container.
    "Error",
    "OOMKilled",
    "ContainerCannotRun",
    "ContainerStatusUnknown",
    "DeadlineExceeded",
    "StartError",
    // `status.reason` of a Failed Pod (eviction, admission, node shutdown).
    "Evicted",
    "Failed",
    "UnexpectedAdmissionError",
    "NodeAffinity",
    "NodeShutdown",
    "Shutdown",
    "Terminated",
];

const PROGRESSING_REASONS: &[&str] = &[
    "Pending",
    "ContainerCreating",
    "PodInitializing",
    "Terminating",
    "SchedulingGated",
];

/// Whether a Status value, without its `Init:` prefix, names a failure.
fn is_failing_reason(reason: &str) -> bool {
    FAILING_REASONS.contains(&reason)
        || reason.starts_with("OutOf")
        || reason.starts_with("ExitCode:")
        || reason.starts_with("Signal:")
}

/// The severity of a Pod: the severity of its Status ([`severity_of`]), except that a
/// Pod whose phase is `Failed` is always failing. A `Failed` Pod that kubectl shows as
/// `Completed` (its containers exited with 0, for example after a graceful node
/// shutdown) keeps the severity of `Completed`, and one that is being deleted the one of
/// `Terminating`.
pub fn pod_severity(status: &str, ready: ReadyCount, phase: Option<&PodPhase>) -> Severity {
    let failed = matches!(phase, Some(PodPhase::Failed));
    if failed && !matches!(status, "Completed" | "Terminating") {
        return Severity::Failing;
    }
    severity_of(status, ready)
}

/// The severity of a Status value alone, when the phase is not known. Prefer
/// [`pod_severity`] for a Pod.
pub fn severity_of(status: &str, ready: ReadyCount) -> Severity {
    let init_part = status.strip_prefix("Init:");
    if is_failing_reason(init_part.unwrap_or(status)) {
        return Severity::Failing;
    }
    if PROGRESSING_REASONS.contains(&status) || init_part.is_some() {
        return Severity::Progressing;
    }
    match status {
        "Running" if ready.ready >= ready.total => Severity::Healthy,
        "Running" | "NotReady" => Severity::Warning,
        "Completed" | "Succeeded" => Severity::Healthy,
        "" | "Unknown" => Severity::Unknown,
        _ => Severity::Warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::condition::{Condition, ConditionStatus};
    use crate::model::interner::Sym;
    use crate::model::pod::{ContainerSpec, LastTerminated};

    fn pod_with(statuses: Vec<ContainerStatus>) -> Pod {
        Pod {
            containers: statuses
                .iter()
                .map(|status| ContainerSpec {
                    name: status.name.clone(),
                    ..ContainerSpec::default()
                })
                .collect(),
            container_statuses: statuses,
            phase: Some(PodPhase::Running),
            ..Pod::default()
        }
    }

    fn waiting(name: &str, reason: &str) -> ContainerStatus {
        ContainerStatus {
            name: Sym::new(name),
            state: ContainerState::Waiting {
                reason: Some(Sym::new(reason)),
                message: None,
            },
            ..ContainerStatus::default()
        }
    }

    fn running(name: &str) -> ContainerStatus {
        ContainerStatus {
            name: Sym::new(name),
            ready: true,
            state: ContainerState::Running,
            ..ContainerStatus::default()
        }
    }

    fn restarted(
        mut status: ContainerStatus,
        count: u32,
        finished_at: UnixMillis,
    ) -> ContainerStatus {
        status.restart_count = count;
        status.last_terminated = Some(LastTerminated {
            reason: Some(Sym::new("Error")),
            exit_code: 1,
            finished_at: Some(finished_at),
        });
        status
    }

    fn sidecar_spec(name: &str) -> ContainerSpec {
        ContainerSpec {
            name: Sym::new(name),
            restart_policy: Some(Sym::new("Always")),
            ..ContainerSpec::default()
        }
    }

    fn condition(condition_type: &str, status: ConditionStatus) -> Condition {
        Condition {
            condition_type: Sym::new(condition_type),
            status,
            ..Condition::default()
        }
    }

    #[test]
    fn running_and_ready() {
        let status = display_status(&pod_with(vec![running("app")]));
        assert_eq!(status.status, "Running");
        assert_eq!(status.ready, ReadyCount { ready: 1, total: 1 });
        assert_eq!(status.severity, Severity::Healthy);
    }

    #[test]
    fn first_waiting_container_wins() {
        let pod = pod_with(vec![
            waiting("app", "CreateContainerConfigError"),
            running("sidecar"),
        ]);
        let status = display_status(&pod);
        assert_eq!(status.status, "CreateContainerConfigError");
        assert_eq!(status.ready, ReadyCount { ready: 1, total: 2 });
        assert_eq!(status.severity, Severity::Failing);
    }

    #[test]
    fn deleted_pod_is_terminating() {
        let mut pod = pod_with(vec![running("app")]);
        pod.meta.deleted_at = Some(1);
        assert_eq!(display_status(&pod).status, "Terminating");
    }

    /// Its containers ended with an error, and a finalizer keeps it: what it does is going away.
    #[test]
    fn a_deleted_pod_whose_containers_ended_is_still_terminating() {
        let mut ended = running("app");
        ended.ready = false;
        ended.state = ContainerState::Terminated {
            reason: Some(Sym::new("Error")),
            exit_code: 137,
            signal: 0,
        };
        let mut pod = pod_with(vec![ended]);
        pod.phase = Some(PodPhase::Failed);
        assert_eq!(display_status(&pod).status, "Error");
        pod.meta.deleted_at = Some(1);
        let status = display_status(&pod);
        assert_eq!(status.status, "Terminating");
        assert_eq!(status.severity, Severity::Progressing);
        // Its Node is lost: nobody knows, as kubectl says.
        pod.reason = Some(Sym::new("NodeLost"));
        assert_eq!(display_status(&pod).status, "Unknown");
    }

    #[test]
    fn waiting_init_container_gives_init_count() {
        let mut pod = pod_with(vec![waiting("app", "PodInitializing")]);
        pod.init_containers = vec![ContainerSpec {
            name: Sym::new("migrate"),
            ..ContainerSpec::default()
        }];
        pod.init_container_statuses = vec![ContainerStatus {
            name: Sym::new("migrate"),
            state: ContainerState::Running,
            ..ContainerStatus::default()
        }];
        pod.conditions = vec![condition("Initialized", ConditionStatus::False)];
        let status = display_status(&pod);
        assert_eq!(status.status, "Init:0/1");
        assert_eq!(status.severity, Severity::Progressing);
    }

    #[test]
    fn initialized_pod_counts_sidecar_restarts() {
        // kubectl: RESTARTS "3 (... ago)", the date of the sidecar restart.
        let mut pod = pod_with(vec![running("app")]);
        pod.init_containers = vec![sidecar_spec("proxy")];
        let mut proxy = restarted(running("proxy"), 3, 9_000);
        proxy.started = Some(true);
        pod.init_container_statuses = vec![proxy];
        pod.conditions = vec![condition("Initialized", ConditionStatus::True)];
        let status = display_status(&pod);
        assert_eq!(status.status, "Running");
        assert_eq!(status.ready, ReadyCount { ready: 2, total: 2 });
        assert_eq!(status.restarts, 3);
        assert_eq!(status.last_restart_at, Some(9_000));
    }

    #[test]
    fn initialized_pod_leaves_out_completed_init_restarts() {
        let mut pod = pod_with(vec![running("app")]);
        pod.init_containers = vec![ContainerSpec {
            name: Sym::new("migrate"),
            ..ContainerSpec::default()
        }];
        let mut migrate = restarted(ContainerStatus::default(), 1, 8_000);
        migrate.name = Sym::new("migrate");
        migrate.state = ContainerState::Terminated {
            reason: Some(Sym::new("Completed")),
            exit_code: 0,
            signal: 0,
        };
        pod.init_container_statuses = vec![migrate];
        let status = display_status(&pod);
        assert_eq!(status.restarts, 0);
        assert_eq!(status.last_restart_at, None);
    }

    #[test]
    fn initializing_pod_counts_init_restarts() {
        let mut pod = pod_with(vec![waiting("app", "PodInitializing")]);
        pod.init_containers = vec![ContainerSpec {
            name: Sym::new("migrate"),
            ..ContainerSpec::default()
        }];
        let migrate = restarted(waiting("migrate", "CrashLoopBackOff"), 4, 7_000);
        pod.init_container_statuses = vec![migrate];
        pod.conditions = vec![condition("Initialized", ConditionStatus::False)];
        let status = display_status(&pod);
        assert_eq!(status.status, "Init:CrashLoopBackOff");
        assert_eq!(status.restarts, 4);
        assert_eq!(status.last_restart_at, Some(7_000));
    }

    #[test]
    fn sidecar_that_exited_with_zero_is_not_counted_ready() {
        // kubectl checks `exitCode == 0` before the started sidecar case.
        let mut pod = pod_with(vec![running("app")]);
        pod.init_containers = vec![sidecar_spec("proxy")];
        pod.init_container_statuses = vec![ContainerStatus {
            name: Sym::new("proxy"),
            ready: true,
            started: Some(true),
            state: ContainerState::Terminated {
                reason: Some(Sym::new("Completed")),
                exit_code: 0,
                signal: 0,
            },
            ..ContainerStatus::default()
        }];
        let status = display_status(&pod);
        assert_eq!(status.ready, ReadyCount { ready: 1, total: 2 });
    }

    #[test]
    fn failed_phase_is_failing_whatever_the_status() {
        let ready = ReadyCount { ready: 0, total: 1 };
        let failed = Some(&PodPhase::Failed);
        assert_eq!(
            pod_severity("SysctlForbidden", ready, failed),
            Severity::Failing
        );
        assert_eq!(pod_severity("Completed", ready, failed), Severity::Healthy);
        assert_eq!(
            pod_severity("SysctlForbidden", ready, Some(&PodPhase::Running)),
            Severity::Warning
        );
    }

    #[test]
    fn failure_reasons_of_failed_pods_are_failing() {
        let ready = ReadyCount { ready: 0, total: 1 };
        for status in [
            "ContainerStatusUnknown",
            "OutOfcpu",
            "OutOfmemory",
            "OutOfpods",
            "StartError",
            "UnexpectedAdmissionError",
            "NodeAffinity",
            "Shutdown",
            "Terminated",
            "PreStopHookError",
            "PostStartHookError",
            "ImageInspectError",
            "RegistryUnavailable",
            "Init:OutOfmemory",
            "Init:StartError",
            "Init:ContainerStatusUnknown",
        ] {
            assert_eq!(severity_of(status, ready), Severity::Failing, "{status}");
        }
    }
}
