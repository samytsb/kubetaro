//! The versions of the APIs Kubernetes stops serving, with what replaces them.
//!
//! Up to 1.32 they come from the deprecation guide of the Kubernetes documentation. After it,
//! from the lifecycle marks of the source (branch `release-1.38`): only beta versions, which
//! are off by default since 1.24. The page only speaks of the ones the cluster serves.
//!
//! The alpha versions are not here: Kubernetes removes them without a warning.

use kd_api::upgrade::{Minor, RemovedApi, Replacement};

/// The last version of Kubernetes whose removals were checked for this table. The marks of
/// the source also announce later ones, which are in the table too.
pub const KNOWN_UNTIL: Minor = Minor(38);

/// One version of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removal {
    /// The first minor version of Kubernetes without it.
    pub removed_in: u32,
    /// Its API group.
    pub group: &'static str,
    /// The version that leaves.
    pub version: &'static str,
    /// The kind.
    pub kind: &'static str,
    /// Its plural.
    pub plural: &'static str,
    /// The group and the version to use instead, and the first minor version that serves it.
    pub instead: Option<(&'static str, &'static str, u32)>,
}

impl Removal {
    /// `group/version`.
    pub fn api_version(&self) -> String {
        format!("{}/{}", self.group, self.version)
    }

    /// The same for the UI.
    pub fn api(&self) -> RemovedApi {
        RemovedApi {
            removed_in: Minor(self.removed_in),
            kind: self.kind.to_string(),
            api_version: self.api_version(),
            replacement: self.instead.map(|(group, version, since)| Replacement {
                api_version: format!("{group}/{version}"),
                since: Minor(since),
            }),
        }
    }
}

/// The versions that leave after `current` and up to `target`, in the order they leave.
pub fn leaving(current: Minor, target: Minor) -> impl Iterator<Item = &'static Removal> {
    REMOVALS
        .iter()
        .filter(move |removal| removal.removed_in > current.0 && removal.removed_in <= target.0)
}

/// The removal of `kind` in `api_version`, when `target` does not serve it any more.
pub fn removal_of(api_version: &str, kind: &str, target: Minor) -> Option<&'static Removal> {
    let (group, version) = api_version.split_once('/')?;
    REMOVALS.iter().find(|removal| {
        removal.kind == kind
            && removal.group == group
            && removal.version == version
            && removal.removed_in <= target.0
    })
}

const ADMISSION: &str = "admissionregistration.k8s.io";
const APPS: &str = "apps";
const AUTHORIZATION: &str = "authorization.k8s.io";
const AUTOSCALING: &str = "autoscaling";
const CERTIFICATES: &str = "certificates.k8s.io";
const EXTENSIONS: &str = "extensions";
const FLOW: &str = "flowcontrol.apiserver.k8s.io";
const NETWORKING: &str = "networking.k8s.io";
const POLICY: &str = "policy";
const RBAC: &str = "rbac.authorization.k8s.io";
const RESOURCE: &str = "resource.k8s.io";
const STORAGE: &str = "storage.k8s.io";

/// A version replaced by another one of the same kind.
const fn to(
    removed_in: u32,
    (group, version): (&'static str, &'static str),
    (kind, plural): (&'static str, &'static str),
    instead: (&'static str, &'static str, u32),
) -> Removal {
    Removal {
        removed_in,
        group,
        version,
        kind,
        plural,
        instead: Some(instead),
    }
}

/// A version nothing replaces.
const fn gone(
    removed_in: u32,
    (group, version): (&'static str, &'static str),
    (kind, plural): (&'static str, &'static str),
) -> Removal {
    Removal {
        removed_in,
        group,
        version,
        kind,
        plural,
        instead: None,
    }
}

const DAEMON_SET: (&str, &str) = ("DaemonSet", "daemonsets");
const DEPLOYMENT: (&str, &str) = ("Deployment", "deployments");
const REPLICA_SET: (&str, &str) = ("ReplicaSet", "replicasets");
const STATEFUL_SET: (&str, &str) = ("StatefulSet", "statefulsets");
const FLOW_SCHEMA: (&str, &str) = ("FlowSchema", "flowschemas");
const PRIORITY_LEVEL: (&str, &str) = ("PriorityLevelConfiguration", "prioritylevelconfigurations");
const HPA: (&str, &str) = ("HorizontalPodAutoscaler", "horizontalpodautoscalers");
const INGRESS: (&str, &str) = ("Ingress", "ingresses");
const POD_SECURITY_POLICY: (&str, &str) = ("PodSecurityPolicy", "podsecuritypolicies");
const DEVICE_CLASS: (&str, &str) = ("DeviceClass", "deviceclasses");
const RESOURCE_CLAIM: (&str, &str) = ("ResourceClaim", "resourceclaims");
const RESOURCE_CLAIM_TEMPLATE: (&str, &str) = ("ResourceClaimTemplate", "resourceclaimtemplates");
const RESOURCE_SLICE: (&str, &str) = ("ResourceSlice", "resourceslices");

/// Every removal, the oldest first.
#[rustfmt::skip]
pub const REMOVALS: &[Removal] = &[
    // The deprecation guide.
    to(16, (EXTENSIONS, "v1beta1"), DAEMON_SET, (APPS, "v1", 9)),
    to(16, (APPS, "v1beta2"), DAEMON_SET, (APPS, "v1", 9)),
    to(16, (EXTENSIONS, "v1beta1"), DEPLOYMENT, (APPS, "v1", 9)),
    to(16, (APPS, "v1beta1"), DEPLOYMENT, (APPS, "v1", 9)),
    to(16, (APPS, "v1beta2"), DEPLOYMENT, (APPS, "v1", 9)),
    to(16, (APPS, "v1beta1"), STATEFUL_SET, (APPS, "v1", 9)),
    to(16, (APPS, "v1beta2"), STATEFUL_SET, (APPS, "v1", 9)),
    to(16, (EXTENSIONS, "v1beta1"), REPLICA_SET, (APPS, "v1", 9)),
    to(16, (APPS, "v1beta1"), REPLICA_SET, (APPS, "v1", 9)),
    to(16, (APPS, "v1beta2"), REPLICA_SET, (APPS, "v1", 9)),
    to(16, (EXTENSIONS, "v1beta1"), ("NetworkPolicy", "networkpolicies"), (NETWORKING, "v1", 8)),
    to(16, (EXTENSIONS, "v1beta1"), POD_SECURITY_POLICY, (POLICY, "v1beta1", 10)),
    to(22, (ADMISSION, "v1beta1"), ("MutatingWebhookConfiguration", "mutatingwebhookconfigurations"), (ADMISSION, "v1", 16)),
    to(22, (ADMISSION, "v1beta1"), ("ValidatingWebhookConfiguration", "validatingwebhookconfigurations"), (ADMISSION, "v1", 16)),
    to(22, ("apiextensions.k8s.io", "v1beta1"), ("CustomResourceDefinition", "customresourcedefinitions"), ("apiextensions.k8s.io", "v1", 16)),
    to(22, ("apiregistration.k8s.io", "v1beta1"), ("APIService", "apiservices"), ("apiregistration.k8s.io", "v1", 10)),
    to(22, ("authentication.k8s.io", "v1beta1"), ("TokenReview", "tokenreviews"), ("authentication.k8s.io", "v1", 6)),
    to(22, (AUTHORIZATION, "v1beta1"), ("LocalSubjectAccessReview", "localsubjectaccessreviews"), (AUTHORIZATION, "v1", 6)),
    to(22, (AUTHORIZATION, "v1beta1"), ("SelfSubjectAccessReview", "selfsubjectaccessreviews"), (AUTHORIZATION, "v1", 6)),
    to(22, (AUTHORIZATION, "v1beta1"), ("SubjectAccessReview", "subjectaccessreviews"), (AUTHORIZATION, "v1", 6)),
    to(22, (AUTHORIZATION, "v1beta1"), ("SelfSubjectRulesReview", "selfsubjectrulesreviews"), (AUTHORIZATION, "v1", 6)),
    to(22, (CERTIFICATES, "v1beta1"), ("CertificateSigningRequest", "certificatesigningrequests"), (CERTIFICATES, "v1", 19)),
    to(22, ("coordination.k8s.io", "v1beta1"), ("Lease", "leases"), ("coordination.k8s.io", "v1", 14)),
    to(22, (EXTENSIONS, "v1beta1"), INGRESS, (NETWORKING, "v1", 19)),
    to(22, (NETWORKING, "v1beta1"), INGRESS, (NETWORKING, "v1", 19)),
    to(22, (NETWORKING, "v1beta1"), ("IngressClass", "ingressclasses"), (NETWORKING, "v1", 19)),
    to(22, (RBAC, "v1beta1"), ("ClusterRole", "clusterroles"), (RBAC, "v1", 8)),
    to(22, (RBAC, "v1beta1"), ("ClusterRoleBinding", "clusterrolebindings"), (RBAC, "v1", 8)),
    to(22, (RBAC, "v1beta1"), ("Role", "roles"), (RBAC, "v1", 8)),
    to(22, (RBAC, "v1beta1"), ("RoleBinding", "rolebindings"), (RBAC, "v1", 8)),
    to(22, ("scheduling.k8s.io", "v1beta1"), ("PriorityClass", "priorityclasses"), ("scheduling.k8s.io", "v1", 14)),
    to(22, (STORAGE, "v1beta1"), ("CSIDriver", "csidrivers"), (STORAGE, "v1", 19)),
    to(22, (STORAGE, "v1beta1"), ("CSINode", "csinodes"), (STORAGE, "v1", 17)),
    to(22, (STORAGE, "v1beta1"), ("StorageClass", "storageclasses"), (STORAGE, "v1", 6)),
    to(22, (STORAGE, "v1beta1"), ("VolumeAttachment", "volumeattachments"), (STORAGE, "v1", 13)),
    to(25, ("batch", "v1beta1"), ("CronJob", "cronjobs"), ("batch", "v1", 21)),
    to(25, ("discovery.k8s.io", "v1beta1"), ("EndpointSlice", "endpointslices"), ("discovery.k8s.io", "v1", 21)),
    to(25, ("events.k8s.io", "v1beta1"), ("Event", "events"), ("events.k8s.io", "v1", 19)),
    to(25, (AUTOSCALING, "v2beta1"), HPA, (AUTOSCALING, "v2", 23)),
    to(25, (POLICY, "v1beta1"), ("PodDisruptionBudget", "poddisruptionbudgets"), (POLICY, "v1", 21)),
    gone(25, (POLICY, "v1beta1"), POD_SECURITY_POLICY),
    to(25, ("node.k8s.io", "v1beta1"), ("RuntimeClass", "runtimeclasses"), ("node.k8s.io", "v1", 20)),
    to(26, (FLOW, "v1beta1"), FLOW_SCHEMA, (FLOW, "v1beta2", 23)),
    to(26, (FLOW, "v1beta1"), PRIORITY_LEVEL, (FLOW, "v1beta2", 23)),
    to(26, (AUTOSCALING, "v2beta2"), HPA, (AUTOSCALING, "v2", 23)),
    to(27, (STORAGE, "v1beta1"), ("CSIStorageCapacity", "csistoragecapacities"), (STORAGE, "v1", 24)),
    to(29, (FLOW, "v1beta2"), FLOW_SCHEMA, (FLOW, "v1", 29)),
    to(29, (FLOW, "v1beta2"), PRIORITY_LEVEL, (FLOW, "v1", 29)),
    to(32, (FLOW, "v1beta3"), FLOW_SCHEMA, (FLOW, "v1", 29)),
    to(32, (FLOW, "v1beta3"), PRIORITY_LEVEL, (FLOW, "v1", 29)),
    // The marks of the source.
    to(33, ("authentication.k8s.io", "v1beta1"), ("SelfSubjectReview", "selfsubjectreviews"), ("authentication.k8s.io", "v1", 28)),
    to(34, (ADMISSION, "v1beta1"), ("ValidatingAdmissionPolicy", "validatingadmissionpolicies"), (ADMISSION, "v1", 30)),
    to(34, (ADMISSION, "v1beta1"), ("ValidatingAdmissionPolicyBinding", "validatingadmissionpolicybindings"), (ADMISSION, "v1", 30)),
    to(37, (NETWORKING, "v1beta1"), ("IPAddress", "ipaddresses"), (NETWORKING, "v1", 33)),
    to(37, (NETWORKING, "v1beta1"), ("ServiceCIDR", "servicecidrs"), (NETWORKING, "v1", 33)),
    to(37, (STORAGE, "v1beta1"), ("VolumeAttributesClass", "volumeattributesclasses"), (STORAGE, "v1", 34)),
    to(38, (RESOURCE, "v1beta1"), DEVICE_CLASS, (RESOURCE, "v1", 34)),
    to(38, (RESOURCE, "v1beta1"), RESOURCE_CLAIM, (RESOURCE, "v1", 34)),
    to(38, (RESOURCE, "v1beta1"), RESOURCE_CLAIM_TEMPLATE, (RESOURCE, "v1", 34)),
    to(38, (RESOURCE, "v1beta1"), RESOURCE_SLICE, (RESOURCE, "v1", 34)),
    to(39, (RESOURCE, "v1beta2"), DEVICE_CLASS, (RESOURCE, "v1", 34)),
    to(39, (RESOURCE, "v1beta2"), RESOURCE_CLAIM, (RESOURCE, "v1", 34)),
    to(39, (RESOURCE, "v1beta2"), RESOURCE_CLAIM_TEMPLATE, (RESOURCE, "v1", 34)),
    to(39, (RESOURCE, "v1beta2"), RESOURCE_SLICE, (RESOURCE, "v1", 34)),
    to(40, (ADMISSION, "v1beta1"), ("MutatingAdmissionPolicy", "mutatingadmissionpolicies"), (ADMISSION, "v1", 36)),
    to(40, (ADMISSION, "v1beta1"), ("MutatingAdmissionPolicyBinding", "mutatingadmissionpolicybindings"), (ADMISSION, "v1", 36)),
    to(40, (CERTIFICATES, "v1beta1"), ("ClusterTrustBundle", "clustertrustbundles"), (CERTIFICATES, "v1", 37)),
    to(40, (CERTIFICATES, "v1beta1"), ("PodCertificateRequest", "podcertificaterequests"), (CERTIFICATES, "v1", 37)),
    to(40, ("storagemigration.k8s.io", "v1beta1"), ("StorageVersionMigration", "storageversionmigrations"), ("storagemigration.k8s.io", "v1", 37)),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_table_is_in_order_and_says_each_version_once() {
        assert!(REMOVALS.is_sorted_by_key(|removal| removal.removed_in));
        let named: BTreeSet<_> = REMOVALS
            .iter()
            .map(|removal| (removal.group, removal.version, removal.kind))
            .collect();
        assert_eq!(named.len(), REMOVALS.len());
        for removal in REMOVALS {
            let lower = removal.kind.to_lowercase();
            assert!(
                removal.plural.starts_with(&lower[..lower.len() - 1]),
                "{removal:?}"
            );
            assert!(removal.version.contains("beta"), "{removal:?}");
            if let Some((group, version, since)) = removal.instead {
                assert!(since <= removal.removed_in, "{removal:?}");
                assert_ne!((group, version), (removal.group, removal.version));
            }
        }
    }

    #[test]
    fn what_leaves_on_the_way_to_a_version() {
        let kinds = |current, target| -> Vec<String> {
            leaving(Minor(current), Minor(target))
                .map(|removal| format!("{} {}", removal.api_version(), removal.kind))
                .collect()
        };
        assert_eq!(
            kinds(31, 32),
            [
                "flowcontrol.apiserver.k8s.io/v1beta3 FlowSchema",
                "flowcontrol.apiserver.k8s.io/v1beta3 PriorityLevelConfiguration",
            ],
        );
        // What the cluster is already past does not come back, and 1.35 removes nothing.
        assert_eq!(kinds(32, 33).len(), 1);
        assert!(kinds(34, 35).is_empty());
        assert_eq!(kinds(36, 37).len(), 3);
        // Two steps at once hold what leaves in each.
        assert_eq!(kinds(31, 34).len(), 5);
    }

    #[test]
    fn a_manifest_is_looked_up_by_its_version_and_its_kind() {
        let of = |api_version, kind, target| {
            removal_of(api_version, kind, Minor(target)).map(|removal| removal.removed_in)
        };
        assert_eq!(of("policy/v1beta1", "PodSecurityPolicy", 32), Some(25));
        assert_eq!(of("policy/v1beta1", "PodDisruptionBudget", 32), Some(25));
        assert_eq!(of("policy/v1", "PodDisruptionBudget", 32), None);
        assert_eq!(of("batch/v1beta1", "CronJob", 24), None);
        assert_eq!(of("extensions/v1beta1", "Ingress", 22), Some(22));
        assert_eq!(of("v1", "Pod", 99), None);
        assert_eq!(of("example.com/v1beta1", "Ingress", 99), None);
    }

    #[test]
    fn the_api_of_the_page_has_its_replacement() {
        let api = removal_of(
            "flowcontrol.apiserver.k8s.io/v1beta3",
            "FlowSchema",
            Minor(32),
        )
        .expect("in the guide")
        .api();
        let replacement = api.replacement.expect("replaced");
        assert_eq!(replacement.api_version, "flowcontrol.apiserver.k8s.io/v1");
        assert_eq!(replacement.since, Minor(29));
        let policy = removal_of("policy/v1beta1", "PodSecurityPolicy", Minor(25))
            .expect("in the guide")
            .api();
        assert_eq!(policy.replacement, None);
    }
}
