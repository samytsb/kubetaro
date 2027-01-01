//! What runs now, from the Pods the app watches: the reports are about it, or about nothing
//! that matters. Pure.

use std::collections::{BTreeMap, HashMap};

use kd_api::resources::KindList;
use kd_api::{Freshness, Kind, ObjectKey};

use crate::argo_rollout::rollout_of;
use crate::model::pod::ContainerSpec;
use crate::model::{Pod, State};
use crate::usage::workloads_of;

/// A kind and a name, in a namespace known from elsewhere.
pub(crate) type Named = (String, String);

/// A container that runs, by what makes its Pods: a ReplicaSet and not its Deployment, as the
/// reports of Trivy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) namespace: String,
    /// What makes its Pods, or the Pod itself.
    pub(super) owner: Named,
    /// The workload: the Deployment or the Rollout above the ReplicaSet.
    pub(super) workload: Named,
    pub(super) container: String,
    pub(super) init: bool,
    pub(super) image: String,
}

/// What runs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Runs {
    /// Each container once, by namespace, owner, container and image.
    pub(super) places: Vec<Place>,
    /// The workload of each Pod, and of what makes them: namespace, kind and name.
    tops: HashMap<(String, String, String), Named>,
    /// Whether the Pods of the whole cluster are followed, and those of the namespaces that
    /// have their own answer.
    everywhere: bool,
    followed: HashMap<String, bool>,
}

/// Whether the Pods of a scope are in the state.
fn holds(freshness: &Freshness) -> bool {
    matches!(
        freshness,
        Freshness::Live | Freshness::Cache { .. } | Freshness::PossiblyStale { .. }
    )
}

fn containers(pod: &Pod) -> impl Iterator<Item = (&ContainerSpec, bool)> {
    let init = pod
        .init_containers
        .iter()
        .map(|container| (container, true));
    init.chain(pod.containers.iter().map(|container| (container, false)))
}

/// The CronJob a Job was made by, from its name: the minute it was due.
pub(super) fn cron_of(job: &str) -> Option<&str> {
    let (name, minute) = job.rsplit_once('-')?;
    (minute.len() == 8 && minute.bytes().all(|byte| byte.is_ascii_digit()) && !name.is_empty())
        .then_some(name)
}

/// What makes `pod`, then the workload above.
pub(super) fn owners(pod: &Pod) -> (Named, Named) {
    let own = || ("Pod".to_string(), pod.meta.name.to_string());
    let found = workloads_of(pod);
    let named = |key: &kd_api::usage::WorkloadKey| (key.kind.to_string(), key.name.to_string());
    let owner = found.first().map_or_else(own, named);
    let top = found.last().map_or_else(own, named);
    let top = match rollout_of(&owner.1, pod) {
        Some(rollout) if owner.0 == "ReplicaSet" => ("Rollout".to_string(), rollout.to_string()),
        _ => top,
    };
    (owner, top)
}

/// The containers of `pod`, those that end before the others first.
pub(super) fn places_of(pod: &Pod) -> Vec<Place> {
    let (owner, workload) = owners(pod);
    containers(pod)
        .filter_map(|(container, init)| {
            Some(Place {
                namespace: pod.meta.namespace.as_ref()?.to_string(),
                owner: owner.clone(),
                workload: workload.clone(),
                container: container.name.to_string(),
                init,
                image: container.image.as_ref()?.to_string(),
            })
        })
        .collect()
}

impl Runs {
    /// What runs in `namespaces`, or in all of them when none is given.
    pub(crate) fn of(state: &State, namespaces: &[String]) -> Runs {
        let mut found: BTreeMap<(String, Named, bool, String, String), Place> = BTreeMap::new();
        let mut runs = Runs::default();
        for pod in state.pods.values() {
            let Some(namespace) = pod.meta.namespace.as_ref().map(ToString::to_string) else {
                continue;
            };
            let picked = namespaces.is_empty() || namespaces.contains(&namespace);
            if pod.has_ended() || !picked {
                continue;
            }
            let (owner, workload) = owners(pod);
            let itself = ("Pod".to_string(), pod.meta.name.to_string());
            for (kind, name) in [&itself, &owner, &workload] {
                runs.tops.insert(
                    (namespace.clone(), kind.clone(), name.clone()),
                    workload.clone(),
                );
            }
            for place in places_of(pod) {
                let key = (
                    place.namespace.clone(),
                    place.owner.clone(),
                    place.init,
                    place.container.clone(),
                    place.image.clone(),
                );
                found.entry(key).or_insert(place);
            }
        }
        runs.places = found.into_values().collect();
        for (scope, freshness) in &state.freshness {
            match (&scope.kind, &scope.namespace) {
                (Kind::Pod, None) => runs.everywhere = holds(freshness),
                (Kind::Pod, Some(namespace)) => {
                    runs.followed.insert(namespace.clone(), holds(freshness));
                }
                _ => {}
            }
        }
        runs
    }

    /// The Pods of `namespace`, each with its workload.
    pub(crate) fn pods(&self, namespace: &str) -> impl Iterator<Item = (&str, &Named)> {
        self.tops
            .iter()
            .filter(move |((own, kind, _), _)| own == namespace && kind == "Pod")
            .map(|((_, _, name), top)| (name.as_str(), top))
    }

    /// The workloads of `namespace` that have a Pod, some more than once.
    pub(crate) fn workloads(&self, namespace: &str) -> impl Iterator<Item = &Named> {
        self.tops
            .iter()
            .filter(move |((own, _, _), _)| own == namespace)
            .map(|(_, top)| top)
    }

    /// Whether the Pods of `namespace` are known: otherwise what a report is about may run.
    pub(super) fn knows(&self, namespace: &str) -> bool {
        self.followed
            .get(namespace)
            .copied()
            .unwrap_or(self.everywhere)
    }

    /// Whether no Pod is known, wherever it is.
    pub(super) fn is_blind(&self) -> bool {
        !self.everywhere && !self.followed.values().any(|holds| *holds)
    }

    /// The workload behind an object a report is about. `None`: it has no Pod any more, and the
    /// report speaks of nothing that runs. What makes no Pod is itself.
    pub(crate) fn top(&self, namespace: Option<&str>, kind: &str, name: &str) -> Option<Named> {
        let itself = || Some((kind.to_string(), name.to_string()));
        let Some(namespace) = namespace else {
            return itself();
        };
        let key = (namespace.to_string(), kind.to_string(), name.to_string());
        if let Some(top) = self.tops.get(&key) {
            return Some(top.clone());
        }
        let passes = matches!(kind, "Pod" | "ReplicaSet" | "Job" | "ReplicationController");
        if passes && self.knows(namespace) {
            None
        } else {
            itself()
        }
    }
}

/// The key of an object the app can open: `group` when the report says it.
pub(crate) fn key_of(
    kinds: &KindList,
    group: Option<&str>,
    kind: &str,
    namespace: Option<&str>,
    name: &str,
) -> Option<ObjectKey> {
    // The usual kinds first: a custom one may have the same name.
    let usual = |own: &str| {
        matches!(own, "" | "apps" | "batch" | "networking.k8s.io" | "policy")
            || own.ends_with(".k8s.io")
    };
    let mut same = kinds
        .kinds
        .iter()
        .filter(|own| own.name == kind && group.is_none_or(|group| own.group == group));
    let found = same
        .clone()
        .find(|own| usual(&own.group))
        .or_else(|| same.next())?;
    Some(ObjectKey {
        kind: found.kind,
        namespace: namespace.filter(|_| found.namespaced).map(str::to_string),
        name: name.to_string(),
    })
}
