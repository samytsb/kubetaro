//! What the comparison leaves out, and what it may show (S5 and S6 of `docs/behaviour.md`): the
//! defaults the API server writes, the labels and the annotations of the tools, and the fields
//! whose text is a name.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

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
pub(super) const SHOWN_LISTS: [&str; 6] = [
    "tolerations",
    "topologySpreadConstraints",
    "hostAliases",
    "nodeSelectorTerms",
    "requiredDuringSchedulingIgnoredDuringExecution",
    "preferredDuringSchedulingIgnoredDuringExecution",
];

/// What can hold a text somebody typed, at any depth: nothing under it is shown.
pub(super) const HIDDEN_PARENTS: [&str; 11] = [
    "annotations",
    "command",
    "data",
    "httpHeaders",
    "options",
    "parameters",
    "stringData",
    "tags",
    "template",
    "templateFrom",
    "volumeAttributes",
];

/// The maps whose keys somebody typed: none of them has a default, and an empty value is one.
pub(super) const TYPED_KEYS: [&str; 10] = [
    "annotations",
    "data",
    "labels",
    "matchLabels",
    "nodeSelector",
    "options",
    "parameters",
    "stringData",
    "tags",
    "volumeAttributes",
];

/// The fields whose text is a name, or a word of Kubernetes. Any other text only differs.
pub(super) const SHOWN_TEXTS: [&str; 81] = [
    "accessModes",
    "add",
    "apiVersion",
    "appArmorProfile",
    "claimName",
    "clusterIP",
    "completionMode",
    "concurrencyPolicy",
    "conditionType",
    "containerName",
    "conversionStrategy",
    "creationPolicy",
    "decodingStrategy",
    "deletionPolicy",
    "divisor",
    "dnsPolicy",
    "driver",
    "drop",
    "effect",
    "engineVersion",
    "externalName",
    "externalTrafficPolicy",
    "externalIPs",
    "fieldPath",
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
    "resource",
    "resourceName",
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
    "storage",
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
pub(super) const KEPT_FALSE: [&str; 6] = [
    "allocateLoadBalancerNodePorts",
    "allowPrivilegeEscalation",
    "automountServiceAccountToken",
    "enableServiceLinks",
    "hostUsers",
    "runAsNonRoot",
];

/// The fields whose empty text says something: no class is not the default class.
pub(super) const KEPT_EMPTY: [&str; 1] = ["storageClassName"];

/// The defaults of a Pod: the same words say something in a container or in a probe.
const POD_DEFAULTS: [(&str, &str); 8] = [
    ("dnsPolicy", "ClusterFirst"),
    ("enableServiceLinks", "true"),
    ("hostUsers", "true"),
    ("preemptionPolicy", "PreemptLowerPriority"),
    ("restartPolicy", "Always"),
    ("schedulerName", "default-scheduler"),
    ("serviceAccountName", "default"),
    ("terminationGracePeriodSeconds", "30"),
];

/// What the API server and the controllers write when nobody did, by the end of the path.
const DEFAULTS: [(&str, &str); 51] = [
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
    ("progressDeadlineSeconds", "600"),
    ("protocol", "TCP"),
    ("recursiveReadOnly", "Disabled"),
    ("refreshInterval", "1h"),
    ("refreshPolicy", "Periodic"),
    ("resourceFieldRef.divisor", "0"),
    ("revisionHistoryLimit", "10"),
    ("scheme", "HTTP"),
    ("serviceAccountToken.expirationSeconds", "3600"),
    ("sessionAffinity", "None"),
    ("strategy.rollingUpdate.maxSurge", "25%"),
    ("strategy.rollingUpdate.maxUnavailable", "25%"),
    ("strategy.type", "RollingUpdate"),
    ("successThreshold", "1"),
    ("successfulJobsHistoryLimit", "3"),
    ("terminationMessagePath", "/dev/termination-log"),
    ("terminationMessagePolicy", "File"),
    ("timeoutSeconds", "1"),
    ("updateStrategy.rollingUpdate.maxSurge", "0"),
    ("updateStrategy.rollingUpdate.maxUnavailable", "1"),
    ("updateStrategy.rollingUpdate.partition", "0"),
    ("updateStrategy.type", "RollingUpdate"),
    ("volumeMode", "Filesystem"),
];

/// Whether the value at `path`, of a container or not, is what stands there when nobody writes
/// it.
pub(super) fn is_default(in_container: bool, path: &str, value: &Value) -> bool {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        _ => return false,
    };
    if !in_container && POD_DEFAULTS.contains(&(path, &text)) {
        return true;
    }
    DEFAULTS.iter().any(|(end, default)| {
        *default == text
            && path
                .strip_suffix(end)
                .is_some_and(|before| before.is_empty() || before.ends_with(['.', ']']))
    })
}

/// The label that says which release, or which Application, an object is of.
const INSTANCE: &str = "app.kubernetes.io/instance";

/// The labels of the tools: the page never says that they differ. An entry that ends with `/`
/// is a whole domain.
const TOOL_LABELS: [&str; 16] = [
    INSTANCE,
    "app.kubernetes.io/managed-by",
    "app.kubernetes.io/version",
    "argocd.argoproj.io/",
    "cattle.io/",
    "controller-revision-hash",
    "field.cattle.io/",
    "helm.sh/",
    "helm.toolkit.fluxcd.io/",
    "k8slens-edit-resource-version",
    "kustomize.toolkit.fluxcd.io/",
    "olm.managed",
    "pod-template-generation",
    "pod-template-hash",
    "reconcile.external-secrets.io/",
    RANCHER,
];

/// The labels Rancher puts on a workload and in the selector of its Service. They hold the
/// namespace.
const RANCHER: &str = "workload.user.cattle.io/";

/// The labels of the older charts of Helm. Anybody can write them too.
const HELM_LABELS: [&str; 3] = ["chart", "heritage", "release"];

/// The annotations of the tools and of the controllers.
const TOOL_ANNOTATIONS: [&str; 18] = [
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
    RANCHER,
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

/// Which labels of an object a tool wrote.
#[derive(Debug, Clone, Default)]
pub(super) struct Owner {
    /// Helm made it, or a tool from a chart.
    helm: bool,
    /// The names its release has there.
    releases: BTreeSet<String>,
}

impl Owner {
    /// The owner of the object that has these labels and these annotations.
    pub(super) fn of(labels: &Map<String, Value>, annotations: &Map<String, Value>) -> Owner {
        let label = |key: &str| labels.get(key).and_then(Value::as_str);
        let helm = label("app.kubernetes.io/managed-by") == Some("Helm")
            || labels.contains_key("heritage")
            || labels.contains_key("helm.sh/chart")
            || annotations
                .keys()
                .any(|own| own.starts_with("meta.helm.sh/"));
        let annotation = annotations.get("meta.helm.sh/release-name");
        let releases = [
            annotation.and_then(Value::as_str),
            label(INSTANCE),
            label("release").filter(|_| helm),
        ];
        Owner {
            helm,
            releases: releases.into_iter().flatten().map(str::to_string).collect(),
        }
    }

    /// Whether a tool or a controller wrote this label.
    pub(super) fn wrote(&self, key: &str) -> bool {
        is_of(&TOOL_LABELS, key) || self.helm && HELM_LABELS.contains(&key)
    }

    /// Whether a tool gave this value to the label of a selector. Any other label there was
    /// chosen: it says which Pods are picked.
    pub(super) fn gave(&self, key: &str, value: &str) -> bool {
        let release = key == INSTANCE || self.helm && key == "release";
        key.starts_with(RANCHER) || release && self.releases.contains(value)
    }
}

/// Whether a tool or a controller wrote this annotation. A checksum follows a ConfigMap or a
/// Secret: what changed there is said there.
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

/// `name` without the hash Kustomize adds to the ConfigMaps and the Secrets it makes
/// (`api-config-7g2k9d8h5t`): it follows the content, so it is another one on each side.
pub(super) fn base_of<'a>(kind: &str, name: &'a str) -> &'a str {
    if !matches!(kind, "ConfigMap" | "Secret") {
        return name;
    }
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
