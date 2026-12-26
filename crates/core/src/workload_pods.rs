//! The Pods of a workload, for its logs: found among the Pods the engine watches
//! already, without a request.
//!
//! - [`pods_of`] finds them by owner: a StatefulSet, a DaemonSet, a ReplicaSet or a Job
//!   is the direct owner of its Pods, and a Deployment owns the ReplicaSet whose name is
//!   its own followed by the `pod-template-hash` of the Pod. A Rollout of Argo Rollouts
//!   does the same with `rollouts-pod-template-hash`.
//! - [`summary`] is what the Logs tab shows of them (the choosers).
//! - [`sources`] is what the log session of the host needs of each: whether the
//!   container started, whether it has a previous run.

use std::cmp::Reverse;
use std::ops::Bound;

use kd_api::detail::{ContainerRole, WorkloadContainer, WorkloadPod, WorkloadPods, reads_pod_logs};
use kd_api::{Kind, ObjectKey};
use serde_json::Value;

use crate::argo_rollout::{is_rollout, rollout_of};
use crate::model::pod::{ContainerState, ContainerStatus};
use crate::model::uid::Uid;
use crate::model::{Pod, State};

/// One container of one Pod of a workload, as a log session reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogSource {
    /// Name of the Pod.
    pub pod: String,
    /// Uid of the Pod: a StatefulSet gives the same name to the next one.
    pub uid: Uid,
    /// The Pod reached `Succeeded` or `Failed`.
    pub finished: bool,
    /// The container has a run to read, the current one or the last one.
    pub started: bool,
    /// Why it has not started (`ContainerCreating`), when the kubelet says so.
    pub waiting: Option<String>,
    /// The container runs now.
    pub running: bool,
    /// `restartCount`.
    pub restarts: u32,
    /// The container has a run before the current one.
    pub has_previous: bool,
}

/// The Pods of the workload `key`, in the order they are read: running before finished,
/// then the newest first. Empty for a kind without such Pods
/// ([`kd_api::detail::reads_pod_logs`]).
pub fn pods_of<'s>(state: &'s State, key: &ObjectKey) -> Vec<&'s Pod> {
    let Some(namespace) = key
        .namespace
        .as_deref()
        .filter(|_| reads_pod_logs(key.kind))
    else {
        return Vec::new();
    };
    let Some(owner_kind) = owner_kind(key.kind) else {
        return Vec::new();
    };
    let start = ObjectKey::namespaced(Kind::Pod, namespace, "");
    let mut pods: Vec<&Pod> = state
        .pods
        .range((Bound::Included(start), Bound::Unbounded))
        .take_while(|(pod, _)| pod.namespace.as_deref() == Some(namespace))
        .map(|(_, pod)| pod)
        .filter(|pod| {
            pod.meta.owner_references.iter().any(|owner| {
                owner.kind.as_str() == owner_kind
                    && match owner_kind {
                        "ReplicaSet" if is_rollout(key.kind) => {
                            rollout_of(owner.name.as_str(), pod) == Some(key.name.as_str())
                        }
                        "ReplicaSet" if key.kind != kind_of("replicasets") => {
                            crate::issues::deployment_of(owner.name.as_str(), pod)
                                == Some(key.name.as_str())
                        }
                        _ => owner.name.as_str() == key.name,
                    }
            })
        })
        .collect();
    // The sort is stable: the names keep their order among Pods of the same age.
    pods.sort_by_key(|pod| (is_finished(pod), Reverse(pod.meta.created_at)));
    pods
}

/// The kind that owns the Pods of a workload of `kind`: a ReplicaSet for a Deployment and
/// for a Rollout.
fn owner_kind(kind: Kind) -> Option<&'static str> {
    if is_rollout(kind) {
        return Some("ReplicaSet");
    }
    [
        ("deployments", "ReplicaSet"),
        ("replicasets", "ReplicaSet"),
        ("statefulsets", "StatefulSet"),
        ("daemonsets", "DaemonSet"),
        ("jobs", "Job"),
    ]
    .into_iter()
    .find(|(plural, _)| kind == kind_of(plural))
    .map(|(_, owner)| owner)
}

/// The kind of a workload from its plural name.
fn kind_of(plural: &str) -> Kind {
    let group = if plural == "jobs" { "batch" } else { "apps" };
    Kind::Resource(kd_api::resources::ResourceId::of(group, plural))
}

fn is_finished(pod: &Pod) -> bool {
    pod.phase.as_ref().is_some_and(|phase| phase.is_terminal())
}

/// What the Logs tab shows of the Pods of a workload: `object` is the workload (`None`
/// until it was read), whose Pod template names the containers even without a Pod.
pub fn summary(object: Option<&Value>, pods: &[&Pod]) -> WorkloadPods {
    let mut containers: Vec<WorkloadContainer> = object
        .and_then(|object| object.pointer("/spec/template/spec"))
        .map(template_containers)
        .unwrap_or_default();
    for pod in pods {
        for (name, role) in containers_of(pod) {
            if !containers.iter().any(|known| known.name == name) {
                containers.push(WorkloadContainer {
                    name: name.to_string(),
                    role,
                });
            }
        }
    }
    containers.sort_by_key(|container| match container.role {
        ContainerRole::Init | ContainerRole::Sidecar => 0,
        ContainerRole::Regular => 1,
        ContainerRole::Ephemeral => 2,
    });
    let default_container = containers
        .iter()
        .find(|container| container.role == ContainerRole::Regular)
        .or_else(|| containers.first())
        .map(|container| container.name.clone());
    WorkloadPods {
        pods: pods
            .iter()
            .map(|pod| WorkloadPod {
                name: pod.meta.name.to_string(),
                restarted: containers_of(pod)
                    .filter(|(name, _)| status_of(pod, name).is_some_and(has_previous))
                    .map(|(name, _)| name.to_string())
                    .collect(),
            })
            .collect(),
        containers,
        default_container,
    }
}

/// The containers of a Pod template: init containers, then regular ones.
fn template_containers(template: &Value) -> Vec<WorkloadContainer> {
    let named = |field: &str, role: fn(&Value) -> ContainerRole| -> Vec<WorkloadContainer> {
        template
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|container| {
                Some(WorkloadContainer {
                    name: container.get("name")?.as_str()?.to_string(),
                    role: role(container),
                })
            })
            .collect()
    };
    let mut containers = named("initContainers", |container| {
        if container.get("restartPolicy").and_then(Value::as_str) == Some("Always") {
            ContainerRole::Sidecar
        } else {
            ContainerRole::Init
        }
    });
    containers.extend(named("containers", |_| ContainerRole::Regular));
    containers
}

/// The containers of `pod` with their role.
fn containers_of(pod: &Pod) -> impl Iterator<Item = (&str, ContainerRole)> {
    let init = pod.init_containers.iter().map(|spec| {
        let role = if spec.is_restartable_init() {
            ContainerRole::Sidecar
        } else {
            ContainerRole::Init
        };
        (spec.name.as_str(), role)
    });
    let regular = pod
        .containers
        .iter()
        .map(|spec| (spec.name.as_str(), ContainerRole::Regular));
    let ephemeral = pod
        .ephemeral_containers
        .iter()
        .map(|spec| (spec.name.as_str(), ContainerRole::Ephemeral));
    init.chain(regular).chain(ephemeral)
}

fn status_of<'p>(pod: &'p Pod, container: &str) -> Option<&'p ContainerStatus> {
    pod.container_statuses
        .iter()
        .chain(&pod.init_container_statuses)
        .chain(&pod.ephemeral_container_statuses)
        .find(|status| status.name.as_str() == container)
}

fn has_previous(status: &ContainerStatus) -> bool {
    status.restart_count > 0 || status.last_terminated.is_some()
}

/// The container `container` of `pods`, in the same order; a Pod without that container
/// (an older or a newer Pod template) is left out.
pub fn sources(pods: &[&Pod], container: &str) -> Vec<LogSource> {
    pods.iter()
        .filter_map(|pod| {
            containers_of(pod).find(|(name, _)| *name == container)?;
            let status = status_of(pod, container);
            let mut source = LogSource {
                pod: pod.meta.name.to_string(),
                uid: pod.meta.uid,
                finished: is_finished(pod),
                started: false,
                waiting: None,
                running: false,
                restarts: status.map_or(0, |status| status.restart_count),
                has_previous: status.is_some_and(has_previous),
            };
            match status.map(|status| &status.state) {
                Some(ContainerState::Running) => {
                    source.started = true;
                    source.running = true;
                }
                Some(ContainerState::Terminated { .. }) => source.started = true,
                Some(ContainerState::Waiting { reason, .. }) => {
                    // Between two runs (`CrashLoopBackOff`), the server gives the last.
                    source.started = source.has_previous;
                    source.waiting = reason.as_ref().map(|reason| reason.to_string());
                }
                // A finished Pod may have lost its statuses: the server answers.
                Some(ContainerState::Unknown) | None => source.started = source.finished,
            }
            Some(source)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use kd_api::resources::ResourceId;
    use serde_json::json;

    use super::*;
    use crate::decode_pod::decode_pod;
    use crate::model::Interner;

    fn workload(group: &str, plural: &str, name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::Resource(ResourceId::of(group, plural)), "shop", name)
    }

    /// A Pod of `owner` created `minute` minutes after an hour.
    fn pod(name: &str, owner: (&str, &str), hash: Option<&str>, minute: u32) -> Value {
        let labels = hash.map_or(json!({}), |hash| json!({"pod-template-hash": hash}));
        json!({
            "metadata": {
                "name": name, "namespace": "shop",
                "uid": format!("00000000-0000-4000-8000-0000000000{minute:02}"),
                "creationTimestamp": format!("2026-12-24T09:{minute:02}:00Z"),
                "labels": labels,
                "ownerReferences": [{
                    "apiVersion": "apps/v1", "kind": owner.0, "name": owner.1,
                    "uid": "11111111-1111-4111-8111-111111111111", "controller": true,
                }],
            },
            "spec": {"containers": [{"name": "app"}, {"name": "proxy"}]},
            "status": {"phase": "Running", "containerStatuses": [
                {"name": "app", "restartCount": 0, "state": {"running": {}}},
                {"name": "proxy", "restartCount": 2, "state": {"waiting": {"reason": "CrashLoopBackOff"}}},
            ]},
        })
    }

    fn state(pods: &[Value]) -> State {
        let mut state = State::default();
        let mut interner = Interner::new();
        for pod in pods {
            let pod = decode_pod(&pod.to_string(), &mut interner).expect("a Pod");
            state.pods.insert(pod.meta.key(Kind::Pod), pod);
        }
        state
    }

    fn names(pods: &[&Pod]) -> Vec<String> {
        pods.iter().map(|pod| pod.meta.name.to_string()).collect()
    }

    #[test]
    fn the_pods_of_a_workload_are_found_by_owner() {
        let mut finished = pod("api-7d9f-old", ("ReplicaSet", "api-7d9f"), Some("7d9f"), 59);
        finished["status"]["phase"] = json!("Failed");
        let state = state(&[
            finished,
            pod(
                "api-7d9f-aaaaa",
                ("ReplicaSet", "api-7d9f"),
                Some("7d9f"),
                1,
            ),
            pod(
                "api-58c4-bbbbb",
                ("ReplicaSet", "api-58c4"),
                Some("58c4"),
                5,
            ),
            // Another Deployment whose name starts the same, and a ReplicaSet alone.
            pod(
                "api-web-7d9f-c",
                ("ReplicaSet", "api-web-7d9f"),
                Some("7d9f"),
                6,
            ),
            pod("api-alone-ddddd", ("ReplicaSet", "api-alone"), None, 7),
            pod("api-0", ("StatefulSet", "api"), None, 8),
            pod("api-job", ("Job", "api"), None, 9),
        ]);
        let of = |group: &str, plural: &str, name: &str| {
            names(&pods_of(&state, &workload(group, plural, name)))
        };
        // Both ReplicaSets of a rollout, the newest first, a finished Pod last.
        assert_eq!(
            of("apps", "deployments", "api"),
            ["api-58c4-bbbbb", "api-7d9f-aaaaa", "api-7d9f-old"]
        );
        assert_eq!(of("apps", "replicasets", "api-58c4"), ["api-58c4-bbbbb"]);
        assert_eq!(of("apps", "replicasets", "api-alone"), ["api-alone-ddddd"]);
        assert_eq!(of("apps", "statefulsets", "api"), ["api-0"]);
        assert_eq!(of("batch", "jobs", "api"), ["api-job"]);
        assert!(of("batch", "cronjobs", "api").is_empty());
    }

    #[test]
    fn the_containers_come_from_the_template_and_the_pods() {
        let state = state(&[pod("db-0", ("StatefulSet", "db"), None, 1)]);
        let pods = pods_of(&state, &workload("apps", "statefulsets", "db"));
        let object = json!({"spec": {"template": {"spec": {
            "initContainers": [{"name": "migrate"}, {"name": "mesh", "restartPolicy": "Always"}],
            "containers": [{"name": "app"}],
        }}}});
        let view = summary(Some(&object), &pods);
        let containers: Vec<(&str, ContainerRole)> = view
            .containers
            .iter()
            .map(|container| (container.name.as_str(), container.role))
            .collect();
        assert_eq!(
            containers,
            [
                ("migrate", ContainerRole::Init),
                ("mesh", ContainerRole::Sidecar),
                ("app", ContainerRole::Regular),
                ("proxy", ContainerRole::Regular),
            ]
        );
        assert_eq!(view.default_container.as_deref(), Some("app"));
        assert_eq!(view.pods[0].restarted, ["proxy"]);
        // Scaled to zero: the template still names the containers.
        let empty = summary(Some(&object), &[]);
        assert_eq!(empty.default_container.as_deref(), Some("app"));
        assert!(empty.pods.is_empty());
    }

    #[test]
    fn a_container_that_never_started_has_nothing_to_read() {
        let mut creating = pod("db-1", ("StatefulSet", "db"), None, 2);
        creating["status"]["phase"] = json!("Pending");
        creating["status"]["containerStatuses"] = json!([
            {"name": "app", "restartCount": 0, "state": {"waiting": {"reason": "ContainerCreating"}}},
        ]);
        let state = state(&[pod("db-0", ("StatefulSet", "db"), None, 1), creating]);
        let pods = pods_of(&state, &workload("apps", "statefulsets", "db"));
        let app = sources(&pods, "app");
        assert_eq!(app[0].pod, "db-1");
        assert!(!app[0].started && !app[0].running);
        assert_eq!(app[0].waiting.as_deref(), Some("ContainerCreating"));
        assert!(app[1].started && app[1].running && !app[1].has_previous);
        // Between two runs, the last one is there to read.
        let proxy = sources(&pods, "proxy");
        assert!(proxy[1].started && !proxy[1].running && proxy[1].has_previous);
        assert!(sources(&pods, "unknown").is_empty());
    }

    #[test]
    fn a_debug_container_has_the_state_the_node_gives() {
        let debugged = |state: Value| {
            let mut pod = pod("db-0", ("StatefulSet", "db"), None, 1);
            pod["spec"]["ephemeralContainers"] = json!([{"name": "debugger-ab12c"}]);
            pod["status"]["ephemeralContainerStatuses"] = state;
            pod
        };
        let source = |pod: Value| {
            let state = state(&[pod]);
            let pods = pods_of(&state, &workload("apps", "statefulsets", "db"));
            sources(&pods, "debugger-ab12c").remove(0)
        };
        let runs = source(debugged(json!([
            {"name": "debugger-ab12c", "state": {"running": {}}}
        ])));
        assert!(runs.started && runs.running);
        let ended = source(debugged(json!([
            {"name": "debugger-ab12c", "state": {"terminated": {"exitCode": 0}}}
        ])));
        assert!(ended.started && !ended.running);
        // Just added: the Node said nothing yet.
        let added = source(debugged(json!([])));
        assert!(!added.started && !added.running);
    }
}
