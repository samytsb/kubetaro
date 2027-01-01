//! Who removes each finalizer, and whether it runs, from the Pods the engine watches.
//!
//! The labels are those the usual install of each controller gives its Pods. Without a Pod
//! that has them, nothing is certain: it may be installed another way, or run outside the
//! cluster.

use kd_api::deletion::{ControllerHop, ControllerSeen, KnownFinalizer};
use kd_api::{Freshness, Kind, ObjectKey};

use crate::model::pod_status::display_status;
use crate::model::{Pod, State};

const NAME: &str = "app.kubernetes.io/name";
const COMPONENT: &str = "app.kubernetes.io/component";

/// Where a controller runs.
enum Runs {
    /// In Kubernetes itself.
    ControlPlane,
    /// Somewhere nothing in the cluster names the same way everywhere.
    Anywhere,
    /// In the Pods that have these labels.
    Pods(&'static [(&'static str, &'static str)]),
}

/// The controller that removes `finalizer` from an object of the API group `group`, and
/// whether it runs.
pub(super) fn controller_of(
    finalizer: KnownFinalizer,
    group: &str,
    state: &State,
) -> ControllerHop {
    let (name, runs) = named(finalizer, group);
    ControllerHop {
        name: name.to_string(),
        seen: match runs {
            Runs::ControlPlane => ControllerSeen::ControlPlane,
            Runs::Anywhere => ControllerSeen::Unknown,
            Runs::Pods(labels) => seen(labels, state),
        },
    }
}

fn named(finalizer: KnownFinalizer, group: &str) -> (&'static str, Runs) {
    use KnownFinalizer as F;
    match finalizer {
        F::NamespaceContent => ("namespace-controller", Runs::ControlPlane),
        F::ClaimProtection => ("pvc-protection-controller", Runs::ControlPlane),
        F::VolumeProtection => ("pv-protection-controller", Runs::ControlPlane),
        F::Foreground | F::Orphan => ("garbage-collector-controller", Runs::ControlPlane),
        F::DefinitionCleanup => ("kube-apiserver", Runs::ControlPlane),
        F::JobTracking => ("job-controller", Runs::ControlPlane),
        F::LoadBalancer => ("cloud-controller-manager", Runs::Anywhere),
        F::VolumeDisk => ("external-provisioner", Runs::Anywhere),
        F::VolumeAttachment => ("external-attacher", Runs::Anywhere),
        F::Snapshot => ("snapshot-controller", Runs::Anywhere),
        F::ArgoResources | F::ArgoHooks => (
            "argocd-application-controller",
            Runs::Pods(&[(NAME, "argocd-application-controller")]),
        ),
        F::ExternalSecret | F::PushSecret | F::SecretStore => (
            "external-secrets",
            Runs::Pods(&[(NAME, "external-secrets")]),
        ),
        F::AwsLoadBalancer => (
            "aws-load-balancer-controller",
            Runs::Pods(&[(NAME, "aws-load-balancer-controller")]),
        ),
        F::Karpenter => ("karpenter", Runs::Pods(&[(NAME, "karpenter")])),
        F::AcmeChallenge => (
            "cert-manager",
            Runs::Pods(&[(NAME, "cert-manager"), (COMPONENT, "controller")]),
        ),
        F::Flux => match group {
            "kustomize.toolkit.fluxcd.io" => (
                "kustomize-controller",
                Runs::Pods(&[("app", "kustomize-controller")]),
            ),
            "helm.toolkit.fluxcd.io" => {
                ("helm-controller", Runs::Pods(&[("app", "helm-controller")]))
            }
            "source.toolkit.fluxcd.io" => (
                "source-controller",
                Runs::Pods(&[("app", "source-controller")]),
            ),
            _ => ("Flux", Runs::Anywhere),
        },
    }
}

/// What the Pods that have `labels` say, when those of every namespace are followed. Offline,
/// what they said last stays.
fn seen(labels: &[(&str, &str)], state: &State) -> ControllerSeen {
    let followed = state.freshness_for(Kind::Pod, None);
    if !matches!(followed, Freshness::Live | Freshness::PossiblyStale { .. }) {
        return ControllerSeen::Unknown;
    }
    let has = |pod: &Pod| {
        labels.iter().all(|(key, value)| {
            pod.meta
                .labels
                .get(key)
                .is_some_and(|found| found.as_str() == *value)
        })
    };
    let mut ready = 0u32;
    let mut total = 0u32;
    let mut shown: Option<(&ObjectKey, &Pod)> = None;
    for (key, pod) in &state.pods {
        if pod.has_ended() || !has(pod) {
            continue;
        }
        total = total.saturating_add(1);
        if pod.is_ready() {
            ready = ready.saturating_add(1);
        }
        // One that is not ready says more than one that is.
        if shown.is_none_or(|(_, held)| held.is_ready() && !pod.is_ready()) {
            shown = Some((key, pod));
        }
    }
    match shown {
        Some((key, pod)) => ControllerSeen::Pods {
            ready,
            total,
            pod: key.clone(),
            status: display_status(pod).status,
        },
        None => ControllerSeen::NotFound {
            label: labels
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(","),
        },
    }
}
