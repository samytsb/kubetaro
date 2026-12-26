//! What the comparison leaves out, and what it may show (S5 and S6 of `docs/behaviour.md`): the
//! defaults the API server writes, the labels and the annotations of the tools, and the fields
//! whose text is a name.

use serde_json::Value;

/// The fields that can name the entries of a list, in the order they are tried.
pub(super) const LIST_KEYS: [&str; 6] = [
    "name",
    "mountPath",
    "devicePath",
    "containerPort",
    "secretKey",
    "key",
];

/// The lists shown on one line: their entries have no name.
pub(super) const SHOWN_LISTS: [&str; 7] = [
    "tolerations",
    "topologySpreadConstraints",
    "hostAliases",
    "imagePullSecrets",
    "nodeSelectorTerms",
    "requiredDuringSchedulingIgnoredDuringExecution",
    "preferredDuringSchedulingIgnoredDuringExecution",
];

/// What can hold a text somebody typed, at any depth: nothing under it is shown.
pub(super) const HIDDEN_PARENTS: [&str; 10] = [
    "annotations",
    "command",
    "data",
    "httpHeaders",
    "options",
    "parameters",
    "stringData",
    "template",
    "templateFrom",
    "volumeAttributes",
];

/// The fields whose text is a name, or a word of Kubernetes. Any other text only differs.
pub(super) const SHOWN_TEXTS: [&str; 73] = [
    "accessModes",
    "add",
    "appArmorProfile",
    "claimName",
    "clusterIP",
    "completionMode",
    "concurrencyPolicy",
    "conversionStrategy",
    "creationPolicy",
    "decodingStrategy",
    "deletionPolicy",
    "dnsPolicy",
    "driver",
    "drop",
    "effect",
    "engineVersion",
    "externalName",
    "externalTrafficPolicy",
    "externalIPs",
    "fsGroupChangePolicy",
    "fsType",
    "hostname",
    "imagePullPolicy",
    "internalTrafficPolicy",
    "ipFamilyPolicy",
    "kind",
    "level",
    "loadBalancerClass",
    "loadBalancerIP",
    "loadBalancerSourceRanges",
    "localhostProfile",
    "maxSurge",
    "maxUnavailable",
    "medium",
    "metadataPolicy",
    "mountPropagation",
    "name",
    "nameservers",
    "nodeName",
    "operator",
    "path",
    "pathType",
    "podManagementPolicy",
    "podReplacementPolicy",
    "port",
    "preemptionPolicy",
    "priorityClassName",
    "procMount",
    "protocol",
    "appProtocol",
    "refreshInterval",
    "refreshPolicy",
    "restartPolicy",
    "role",
    "runtimeClassName",
    "schedulerName",
    "scheme",
    "searches",
    "secretName",
    "service",
    "serviceAccountName",
    "serviceName",
    "sessionAffinity",
    "sizeLimit",
    "storageClassName",
    "subdomain",
    "terminationMessagePath",
    "terminationMessagePolicy",
    "timeZone",
    "topologyKey",
    "type",
    "version",
    "volumeMode",
];

/// The fields that are on by default: `false` says something there.
pub(super) const KEPT_FALSE: [&str; 5] = [
    "allocateLoadBalancerNodePorts",
    "allowPrivilegeEscalation",
    "automountServiceAccountToken",
    "enableServiceLinks",
    "runAsNonRoot",
];

/// What the API server and the controllers write when nobody did, by the end of the path.
const DEFAULTS: [(&str, &str); 57] = [
    ("allocateLoadBalancerNodePorts", "true"),
    ("backoffLimit", "6"),
    ("completionMode", "NonIndexed"),
    ("completions", "1"),
    ("concurrencyPolicy", "Allow"),
    ("conversionStrategy", "Default"),
    ("creationPolicy", "Owner"),
    ("decodingStrategy", "None"),
    ("defaultMode", "420"),
    ("deletionPolicy", "Retain"),
    ("dnsPolicy", "ClusterFirst"),
    ("enableServiceLinks", "true"),
    ("engineVersion", "v2"),
    ("externalTrafficPolicy", "Cluster"),
    ("failedJobsHistoryLimit", "1"),
    ("failureThreshold", "3"),
    ("fieldRef.apiVersion", "v1"),
    ("initialDelaySeconds", "0"),
    ("internalTrafficPolicy", "Cluster"),
    ("ipFamilyPolicy", "SingleStack"),
    ("mergePolicy", "Replace"),
    ("metadataPolicy", "None"),
    ("minReadySeconds", "0"),
    ("nullBytePolicy", "Ignore"),
    ("parallelism", "1"),
    ("periodSeconds", "10"),
    ("persistentVolumeClaimRetentionPolicy.whenDeleted", "Retain"),
    ("persistentVolumeClaimRetentionPolicy.whenScaled", "Retain"),
    ("podManagementPolicy", "OrderedReady"),
    ("podReplacementPolicy", "TerminatingOrFailed"),
    ("preemptionPolicy", "PreemptLowerPriority"),
    ("progressDeadlineSeconds", "600"),
    ("protocol", "TCP"),
    ("recursiveReadOnly", "Disabled"),
    ("refreshInterval", "1h"),
    ("refreshInterval", "1h0m0s"),
    ("refreshPolicy", "Periodic"),
    ("restartPolicy", "Always"),
    ("revisionHistoryLimit", "10"),
    ("schedulerName", "default-scheduler"),
    ("scheme", "HTTP"),
    ("serviceAccountName", "default"),
    ("sessionAffinity", "None"),
    ("strategy.rollingUpdate.maxSurge", "25%"),
    ("strategy.rollingUpdate.maxUnavailable", "25%"),
    ("strategy.type", "RollingUpdate"),
    ("successThreshold", "1"),
    ("successfulJobsHistoryLimit", "3"),
    ("terminationGracePeriodSeconds", "30"),
    ("terminationMessagePath", "/dev/termination-log"),
    ("terminationMessagePolicy", "File"),
    ("timeoutSeconds", "1"),
    ("updateStrategy.rollingUpdate.maxSurge", "0"),
    ("updateStrategy.rollingUpdate.maxUnavailable", "1"),
    ("updateStrategy.rollingUpdate.partition", "0"),
    ("updateStrategy.type", "RollingUpdate"),
    ("volumeMode", "Filesystem"),
];

/// Whether the value at `path` is what stands there when nobody writes it.
pub(super) fn is_default(path: &str, value: &Value) -> bool {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        _ => return false,
    };
    DEFAULTS.iter().any(|(end, default)| {
        *default == text
            && path
                .strip_suffix(end)
                .is_some_and(|before| before.is_empty() || before.ends_with(['.', ']']))
    })
}

/// The labels of the tools: the page never says that they differ. An entry that ends with `/`
/// is a whole domain.
const TOOL_LABELS: [&str; 17] = [
    "app.kubernetes.io/instance",
    "app.kubernetes.io/managed-by",
    "app.kubernetes.io/version",
    "argocd.argoproj.io/",
    "chart",
    "controller-revision-hash",
    "field.cattle.io/",
    "helm.sh/",
    "helm.toolkit.fluxcd.io/",
    "heritage",
    "k8slens-edit-resource-version",
    "kustomize.toolkit.fluxcd.io/",
    "olm.managed",
    "pod-template-generation",
    "pod-template-hash",
    "reconcile.external-secrets.io/",
    "release",
];

/// The annotations of the tools and of the controllers.
const TOOL_ANNOTATIONS: [&str; 17] = [
    "argocd.argoproj.io/",
    "autoscaling.alpha.kubernetes.io/",
    "cattle.io/",
    "control-plane.alpha.kubernetes.io/",
    "deployment.kubernetes.io/",
    "deprecated.daemonset.template.generation",
    "endpoints.kubernetes.io/",
    "field.cattle.io/",
    "helm.sh/",
    "kubectl.kubernetes.io/",
    "kustomize.toolkit.fluxcd.io/",
    "meta.helm.sh/",
    "pv.kubernetes.io/",
    "reconcile.external-secrets.io/",
    "reconcile.fluxcd.io/",
    "reloader.stakater.com/last-reloaded-from",
    "rollout.argoproj.io/",
];

fn is_of(names: &[&str], key: &str) -> bool {
    names.iter().any(|own| {
        if own.ends_with('/') {
            key.starts_with(own)
        } else {
            key == *own
        }
    })
}

/// Whether a tool or a controller wrote this label.
pub(super) fn is_tool_label(key: &str) -> bool {
    is_of(&TOOL_LABELS, key)
}

/// The same for an annotation. A checksum follows a ConfigMap or a Secret: what changed there is
/// said there.
pub(super) fn is_tool_annotation(key: &str) -> bool {
    is_of(&TOOL_ANNOTATIONS, key) || key.contains("checksum") || key.contains("/hash")
}

/// The ConfigMaps each namespace gets from the cluster.
pub(super) const CLUSTER_CONFIG_MAPS: [&str; 4] = [
    "istio-ca-root-cert",
    "kube-root-ca.crt",
    "linkerd-identity-trust-roots",
    "openshift-service-ca.crt",
];

/// The Secrets Kubernetes and Helm write for themselves, by type.
pub(super) fn is_own_secret(kind: &str) -> bool {
    matches!(
        kind,
        "helm.sh/release.v1"
            | "kubernetes.io/service-account-token"
            | "bootstrap.kubernetes.io/token"
    )
}

/// The letters of the hash Kustomize adds to a name.
const HASH_LETTERS: &str = "bcdfghkmt2456789";

/// `name` without the hash Kustomize adds to it (`api-config-7g2k9d8h5t`): it follows the
/// content, so it is another one on each side.
pub(super) fn base_name(name: &str) -> &str {
    match name.rsplit_once('-') {
        Some((base, hash))
            if !base.is_empty()
                && hash.len() == 10
                && hash.chars().all(|own| HASH_LETTERS.contains(own)) =>
        {
            base
        }
        _ => name,
    }
}

/// The name and the version of a chart, as the label `helm.sh/chart` writes them
/// (`kube-prometheus-stack-61.3.2`).
pub(super) fn chart_of(label: &str) -> Option<(&str, &str)> {
    label
        .match_indices('-')
        .map(|(at, _)| (&label[..at], &label[at + 1..]))
        .find(|(name, version)| {
            // `19.1.0`: a number before the first point.
            let digits = version.strip_prefix('v').unwrap_or(version);
            let major = digits.split_once('.').map(|(major, _)| major);
            !name.is_empty()
                && major.is_some_and(|own| {
                    !own.is_empty() && own.chars().all(|own| own.is_ascii_digit())
                })
        })
}
