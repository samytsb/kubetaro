//! Names of the stories of the generated dataset the testkit serves, which the tests refer to.
//!
//! The generated dataset holds, around its ordinary Pods and ExternalSecrets, the full
//! scenario S1:
//! the SecretStore `payments/vault-backend` (provider `kubernetes`) is denied access to
//! its source, so the ExternalSecret `payments/db-credentials` fails with
//! `SecretSyncedError`, the Secret `payments/db-credentials` lacks the key `password`,
//! and the three Pods of the ReplicaSet `payments/api-7d9f8c6b5` are in
//! `CreateContainerConfigError` with the kubelet message that names the key.
//!
//! Two more stories live in the same namespace, so that the chain panel shows every
//! part of its anatomy from the generated dataset:
//!
//! - **multi-track** ("Autres pistes (n)"): the two Pods of the ReplicaSet
//!   `payments/checkout-5c7d9b8f4` read the key `api-token` from the Secret
//!   `payments/gateway-credentials`, which the synced ExternalSecret of the same name
//!   writes without mapping that key (main track, `rule.key_unmapped`, error); their
//!   `imagePullSecrets` names `payments/regcred`, which does not exist, and a kubelet
//!   Event says so (other track, `rule.image_pull_secret`, warning); they also import the
//!   ConfigMap `payments/checkout-config` with `envFrom`, which is fine (a healthy node);
//! - **S4** (a warning, "Ce Pod est Ready, avec un avertissement"): the ExternalSecret
//!   `payments/session-keys` reads from the denied S1 store, so its sync fails, but its
//!   Secret still holds the key `signing-key`: the two Pods of the ReplicaSet
//!   `payments/worker-6b8d5f7c9` run with the old value (`rule.secret_stale`, warning).
//!
//! Three more stories give the Issues screen the rows of its mockup (frame A1), around
//! the S1 store (whose denial is the standard API-server message, so that the pane can
//! build its "Check the permission" command):
//!
//! - **crash loop**: the Deployment `checkout/checkout-api` (ReplicaSet
//!   `checkout-api-7f9c4d`), 4 of its 6 Pods in `CrashLoopBackOff` for 2 h 48 min, a
//!   `BackOff` Warning Event on the first one;
//! - **unschedulable**: the Deployment `analytics/spark-worker` (ReplicaSet
//!   `spark-worker-5d8b9`), 17 of its 20 Pods `Pending` with `PodScheduled=False`
//!   (`Unschedulable`) for 6 minutes, a `FailedScheduling` Warning Event;
//! - **resolving**: the Deployment `search/search-indexer` (ReplicaSet
//!   `search-indexer-6c5f8d7b9`), 2 of its 3 Pods in `ImagePullBackOff` for 1 h 12 min.
//!   Nothing repairs them any more: the story keeps its name only.
//!
//! Every ReplicaSet Pod carries the `pod-template-hash` label of its ReplicaSet name, as
//! a Deployment's Pods do; the story namespaces are added to a smaller dataset that
//! lacks them.

use kd_api::resources::ResourceId;
use kd_api::{Kind, ObjectKey};

/// Namespace of scenario S1 (always the first namespace of the dataset).
pub const S1_NAMESPACE: &str = "payments";

/// The failing ExternalSecret of S1.
pub const S1_EXTERNAL_SECRET: &str = "db-credentials";

/// The SecretStore of S1 (provider `kubernetes`, access denied).
pub const S1_SECRET_STORE: &str = "vault-backend";

/// The Secret written by the S1 ExternalSecret (key `username` only).
pub const S1_SECRET: &str = "db-credentials";

/// The ReplicaSet that owns the S1 Pods.
pub const S1_REPLICA_SET: &str = "api-7d9f8c6b5";

/// The three S1 Pods, in `CreateContainerConfigError`.
pub const S1_PODS: [&str; 3] = [
    "api-7d9f8c6b5-4xk2p",
    "api-7d9f8c6b5-9wq7z",
    "api-7d9f8c6b5-tmd8r",
];

/// The kubelet message of the S1 Pods.
pub const S1_KUBELET_MESSAGE: &str = "couldn't find key password in Secret payments/db-credentials";

/// Key of the S1 ExternalSecret.
pub fn s1_external_secret() -> ObjectKey {
    ObjectKey::namespaced(Kind::ExternalSecret, S1_NAMESPACE, S1_EXTERNAL_SECRET)
}

/// Key of the first S1 Pod.
pub fn s1_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, S1_NAMESPACE, S1_PODS[0])
}

// ---- multi-track story ----

/// The ReplicaSet of the multi-track story.
pub const MULTI_REPLICA_SET: &str = "checkout-5c7d9b8f4";

/// The two Pods of the multi-track story, in `CreateContainerConfigError`.
pub const MULTI_PODS: [&str; 2] = ["checkout-5c7d9b8f4-h2x7m", "checkout-5c7d9b8f4-q9v4n"];

/// The ExternalSecret (synced) and the Secret it writes.
pub const MULTI_SECRET: &str = "gateway-credentials";

/// The keys the ExternalSecret maps and the Secret holds.
pub const MULTI_SECRET_KEYS: [&str; 2] = ["merchant-id", "api-key"];

/// The key the Pods read and nobody maps.
pub const MULTI_MISSING_KEY: &str = "api-token";

/// The pull Secret the Pods name and that does not exist.
pub const MULTI_PULL_SECRET: &str = "regcred";

/// The ConfigMap the Pods import with `envFrom` (present: a healthy node).
pub const MULTI_CONFIG_MAP: &str = "checkout-config";

/// The kubelet message of the multi-track Pods.
pub const MULTI_KUBELET_MESSAGE: &str =
    "couldn't find key api-token in Secret payments/gateway-credentials";

/// The kubelet Event about the missing pull Secret.
pub const MULTI_PULL_EVENT_MESSAGE: &str = "Unable to retrieve some image pull secrets (regcred); attempting to pull the image may not succeed.";

/// Key of the first multi-track Pod (the start of its chain).
pub fn multi_track_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, S1_NAMESPACE, MULTI_PODS[0])
}

// ---- S4 story ----

/// The ExternalSecret of the S4 story (failing, store denied) and its Secret (stale).
pub const S4_SECRET: &str = "session-keys";

/// The key the S4 Pods read; the stale Secret still has it.
pub const S4_KEY: &str = "signing-key";

/// The ReplicaSet of the S4 story.
pub const S4_REPLICA_SET: &str = "worker-6b8d5f7c9";

/// The two S4 Pods, `Running` and ready.
pub const S4_PODS: [&str; 2] = ["worker-6b8d5f7c9-m4p7z", "worker-6b8d5f7c9-t8w3c"];

/// Key of the first S4 Pod (the start of its chain).
pub fn s4_pod() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, S1_NAMESPACE, S4_PODS[0])
}

/// Every Pod of the stories (S1 first).
pub fn story_pods() -> impl Iterator<Item = &'static str> {
    S1_PODS.into_iter().chain(MULTI_PODS).chain(S4_PODS)
}

// ---- Issues stories ----

/// Namespace of the crash-looping Deployment `checkout-api`.
pub const CRASH_NAMESPACE: &str = "checkout";

/// The ReplicaSet of that Deployment.
pub const CRASH_REPLICA_SET: &str = "checkout-api-7f9c4d";

/// Its Pods: the first [`CRASH_LOOPING`] in `CrashLoopBackOff`, the others running.
pub const CRASH_PODS: [&str; 6] = [
    "checkout-api-7f9c4d-x2k8q",
    "checkout-api-7f9c4d-b7n4w",
    "checkout-api-7f9c4d-m3p9t",
    "checkout-api-7f9c4d-r6d2v",
    "checkout-api-7f9c4d-h5k8z",
    "checkout-api-7f9c4d-t2w9x",
];

/// How many of [`CRASH_PODS`] crash-loop.
pub const CRASH_LOOPING: usize = 4;

/// Namespace of the Deployment `spark-worker`, whose Pods cannot be scheduled.
pub const UNSCHEDULABLE_NAMESPACE: &str = "analytics";

/// The ReplicaSet of that Deployment.
pub const UNSCHEDULABLE_REPLICA_SET: &str = "spark-worker-5d8b9";

/// Its first Pod (named by the `FailedScheduling` Event).
pub const UNSCHEDULABLE_FIRST_POD: &str = "spark-worker-5d8b9-qm2lp";

/// How many of its Pods are pending, and how many run.
pub const UNSCHEDULABLE_PENDING: usize = 17;

/// How many of its Pods run.
pub const UNSCHEDULABLE_RUNNING: usize = 3;

/// The scheduler message of its pending Pods.
pub const UNSCHEDULABLE_MESSAGE: &str = "0/500 nodes are available: 2 node(s) were unschedulable, 5 node(s) had untolerated taint {node.kubernetes.io/not-ready: }, 493 Insufficient memory. preemption: 0/500 nodes are available: 500 No preemption victims found for incoming pod.";

/// Namespace of the Deployment `search-indexer` (the "resolving" story).
pub const RESOLVING_NAMESPACE: &str = "search";

/// The ReplicaSet of that Deployment.
pub const RESOLVING_REPLICA_SET: &str = "search-indexer-6c5f8d7b9";

/// Its Pods: the first [`RESOLVING_FAILING`] in `ImagePullBackOff`.
pub const RESOLVING_PODS: [&str; 3] = [
    "search-indexer-6c5f8d7b9-k4v7p",
    "search-indexer-6c5f8d7b9-w8c2n",
    "search-indexer-6c5f8d7b9-z5q3j",
];

/// How many of [`RESOLVING_PODS`] fail.
pub const RESOLVING_FAILING: usize = 2;

/// The key of a Deployment (as the generic browser and the Issues screen name it).
pub fn deployment(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey {
        kind: Kind::Resource(ResourceId::of("apps", "deployments")),
        namespace: Some(namespace.to_string()),
        name: name.to_string(),
    }
}
