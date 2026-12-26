//! What the API server sends, reduced to what the rules read: every other field is skipped
//! while the text is parsed.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::UnixMillis;
use kd_api::text::display_safe;
use kd_api::upgrade::Minor;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::kinds::Selector;
use crate::model::time::parse_rfc3339_millis;

/// The annotation of the Pods the kubelet starts from a file of its Node.
const MIRROR: &str = "kubernetes.io/config.mirror";

/// One page of a list.
#[derive(Debug, Deserialize)]
pub(crate) struct Page<T> {
    /// `NodeList`: proves that this is a list.
    #[serde(default)]
    kind: String,
    #[serde(default)]
    metadata: PageMeta,
    // Go writes `null` for a list it never filled.
    items: Option<Vec<T>>,
}

#[derive(Debug, Default, Deserialize)]
struct PageMeta {
    #[serde(rename = "continue", default)]
    next: Option<String>,
}

impl<T: for<'de> Deserialize<'de>> Page<T> {
    /// The objects of `body` and the token of the next page. `None`: not a list.
    pub(crate) fn read(body: &[u8]) -> Option<(Vec<T>, Option<String>)> {
        let page: Page<T> = serde_json::from_slice(body).ok()?;
        page.kind.ends_with("List").then(|| {
            (
                page.items.unwrap_or_default(),
                page.metadata.next.filter(|token| !token.is_empty()),
            )
        })
    }
}

/// A `null` as if it was not there.
fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Meta {
    pub(super) namespace: Option<String>,
    pub(super) name: String,
    generation: i64,
    deletion_timestamp: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub(super) labels: BTreeMap<String, String>,
    #[serde(deserialize_with = "or_default")]
    annotations: BTreeMap<String, serde::de::IgnoredAny>,
    #[serde(deserialize_with = "or_default")]
    owner_references: Vec<Owner>,
    #[serde(deserialize_with = "or_default")]
    pub(super) managed_fields: Vec<Written>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Owner {
    kind: String,
    controller: Option<bool>,
}

/// One entry of `managedFields`: who wrote, in which version, when.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Written {
    pub(super) manager: String,
    pub(super) api_version: String,
    time: Option<String>,
}

impl Written {
    pub(super) fn at(&self) -> Option<UnixMillis> {
        parse_rfc3339_millis(self.time.as_deref()?).ok()
    }
}

/// An object in metadata form.
#[derive(Debug, Deserialize)]
pub(super) struct Head {
    #[serde(default)]
    pub(super) metadata: Meta,
}

// ---------------------------------------------------------------- the Nodes

#[derive(Debug, Deserialize)]
pub(super) struct NodeWire {
    #[serde(default)]
    metadata: Meta,
    #[serde(default)]
    status: NodeStatus,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct NodeStatus {
    node_info: NodeInfo,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct NodeInfo {
    kubelet_version: String,
}

/// A Node and the minor version of its kubelet, when it can be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeFact {
    pub(super) name: String,
    pub(super) kubelet: Option<Minor>,
}

impl From<NodeWire> for NodeFact {
    fn from(node: NodeWire) -> Self {
        NodeFact {
            name: node.metadata.name,
            kubelet: Minor::parse(&node.status.node_info.kubelet_version),
        }
    }
}

// ---------------------------------------------------------------- the Pods

#[derive(Debug, Deserialize)]
pub(super) struct PodWire {
    #[serde(default)]
    metadata: Meta,
    #[serde(default)]
    spec: PodSpec,
    #[serde(default)]
    status: PodStatus,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PodSpec {
    node_name: Option<String>,
    #[serde(deserialize_with = "or_default")]
    volumes: Vec<PodVolume>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PodVolume {
    empty_dir: Option<serde::de::IgnoredAny>,
    persistent_volume_claim: Option<Claim>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Claim {
    claim_name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PodStatus {
    phase: String,
    #[serde(deserialize_with = "or_default")]
    conditions: Vec<Condition>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Condition {
    #[serde(rename = "type")]
    name: String,
    status: String,
    reason: String,
}

/// A Pod as a drain sees it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct PodFact {
    pub(super) namespace: String,
    pub(super) name: String,
    pub(super) labels: BTreeMap<String, String>,
    /// Its Node: a Pod without one is on no Node to drain.
    pub(super) node: Option<String>,
    /// The kind of its controller.
    pub(super) controller: Option<String>,
    /// The kubelet started it from a file: `kubectl drain` leaves it.
    pub(super) mirror: bool,
    /// It is being deleted.
    pub(super) leaving: bool,
    pub(super) pending: bool,
    pub(super) ended: bool,
    pub(super) ready: bool,
    pub(super) empty_dir: bool,
    /// The claims it mounts.
    pub(super) claims: Vec<String>,
}

impl From<PodWire> for PodFact {
    fn from(pod: PodWire) -> Self {
        let phase = pod.status.phase.as_str();
        PodFact {
            namespace: pod.metadata.namespace.unwrap_or_default(),
            name: pod.metadata.name,
            node: pod.spec.node_name.filter(|node| !node.is_empty()),
            controller: pod
                .metadata
                .owner_references
                .into_iter()
                .find(|owner| owner.controller == Some(true))
                .map(|owner| owner.kind),
            mirror: pod.metadata.annotations.contains_key(MIRROR),
            leaving: pod.metadata.deletion_timestamp.is_some(),
            pending: phase == "Pending",
            ended: matches!(phase, "Succeeded" | "Failed"),
            ready: pod
                .status
                .conditions
                .iter()
                .any(|condition| condition.name == "Ready" && condition.status == "True"),
            empty_dir: pod.spec.volumes.iter().any(|own| own.empty_dir.is_some()),
            claims: pod
                .spec
                .volumes
                .into_iter()
                .filter_map(|volume| volume.persistent_volume_claim)
                .map(|claim| claim.claim_name)
                .collect(),
            labels: pod.metadata.labels,
        }
    }
}

// ---------------------------------------------------------------- the budgets

#[derive(Debug, Deserialize)]
pub(super) struct BudgetWire {
    #[serde(default)]
    metadata: Meta,
    #[serde(default)]
    spec: BudgetSpec,
    #[serde(default)]
    status: BudgetStatus,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct BudgetSpec {
    selector: Option<Value>,
    unhealthy_pod_eviction_policy: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct BudgetStatus {
    observed_generation: i64,
    disruptions_allowed: i64,
    current_healthy: u32,
    desired_healthy: u32,
    expected_pods: u32,
    #[serde(deserialize_with = "or_default")]
    conditions: Vec<Condition>,
}

/// A budget, with what Kubernetes worked out of it.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct BudgetFact {
    pub(super) namespace: String,
    pub(super) name: String,
    /// `None` selects no Pod; an empty one every Pod of the namespace.
    pub(super) selector: Option<Selector>,
    /// A Pod that is not ready may always go.
    pub(super) unready_may_go: bool,
    /// Kubernetes has not read its last change.
    pub(super) unread: bool,
    /// Kubernetes cannot count its Pods.
    pub(super) failed: bool,
    pub(super) allowed: i64,
    pub(super) ready: u32,
    pub(super) needs: u32,
    pub(super) covers: u32,
}

impl From<BudgetWire> for BudgetFact {
    fn from(budget: BudgetWire) -> Self {
        let status = budget.status;
        BudgetFact {
            namespace: budget.metadata.namespace.unwrap_or_default(),
            name: budget.metadata.name,
            selector: budget
                .spec
                .selector
                .filter(|selector| !selector.is_null())
                .map(|selector| Selector::from_label_selector(Some(&selector))),
            unready_may_go: budget.spec.unhealthy_pod_eviction_policy.as_deref()
                == Some("AlwaysAllow"),
            unread: status.observed_generation < budget.metadata.generation,
            failed: status.conditions.iter().any(|condition| {
                condition.name == "DisruptionAllowed" && condition.reason == "SyncFailed"
            }),
            allowed: status.disruptions_allowed,
            ready: status.current_healthy,
            needs: status.desired_healthy,
            covers: status.expected_pods,
        }
    }
}

// ---------------------------------------------------------------- the workloads

#[derive(Debug, Deserialize)]
pub(super) struct WorkloadWire {
    #[serde(default)]
    pub(super) metadata: Meta,
    #[serde(default)]
    spec: WorkloadSpec,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WorkloadSpec {
    replicas: Option<i64>,
}

impl WorkloadWire {
    /// Whether it runs one Pod: what is not written is one.
    pub(super) fn is_single(&self) -> bool {
        self.spec.replicas.unwrap_or(1) == 1
    }
}

// ---------------------------------------------------------------- the volumes

#[derive(Debug, Deserialize)]
pub(super) struct VolumeWire {
    #[serde(default)]
    spec: VolumeSpec,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VolumeSpec {
    local: Option<serde::de::IgnoredAny>,
    host_path: Option<serde::de::IgnoredAny>,
    node_affinity: Option<serde::de::IgnoredAny>,
    claim_ref: Option<ClaimRef>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ClaimRef {
    namespace: String,
    name: String,
}

impl VolumeWire {
    /// The claim of a volume that is a folder or a disk of one Node.
    pub(super) fn claim_on_a_node(self) -> Option<(String, String)> {
        let spec = self.spec;
        let on_a_node =
            (spec.local.is_some() || spec.host_path.is_some()) && spec.node_affinity.is_some();
        spec.claim_ref
            .filter(|_| on_a_node)
            .map(|claim| (claim.namespace, claim.name))
    }
}

// ---------------------------------------------------------------- the webhooks

#[derive(Debug, Deserialize)]
pub(super) struct WebhooksWire {
    #[serde(default)]
    metadata: Meta,
    #[serde(default)]
    webhooks: Option<Vec<WebhookWire>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct WebhookWire {
    name: String,
    failure_policy: Option<String>,
    client_config: ClientConfig,
    #[serde(deserialize_with = "or_default")]
    rules: Vec<Rule>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ClientConfig {
    service: Option<ClaimRef>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Rule {
    #[serde(deserialize_with = "or_default")]
    resources: Vec<String>,
}

/// The webhooks of one configuration that refuse what they cannot check, by Service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WebhookFact {
    /// The object they are written in.
    pub(super) configuration: String,
    /// Whether it changes the objects (or only accepts them).
    pub(super) mutating: bool,
    pub(super) names: Vec<String>,
    /// The namespace and the name of the Service. `None`: a URL out of the cluster.
    pub(super) service: Option<(String, String)>,
    pub(super) resources: BTreeSet<String>,
}

impl WebhooksWire {
    pub(super) fn facts(self, mutating: bool) -> Vec<WebhookFact> {
        let mut facts: Vec<WebhookFact> = Vec::new();
        for webhook in self.webhooks.unwrap_or_default() {
            // `Fail` is the default of `v1`.
            if webhook.failure_policy.as_deref().unwrap_or("Fail") != "Fail" {
                continue;
            }
            let service = webhook
                .client_config
                .service
                .map(|service| (service.namespace, service.name));
            let resources = webhook.rules.into_iter().flat_map(|rule| rule.resources);
            let known = facts.iter_mut().find(|fact| fact.service == service);
            if let Some(fact) = known {
                fact.names.push(webhook.name);
                fact.resources.extend(resources);
                continue;
            }
            facts.push(WebhookFact {
                configuration: self.metadata.name.clone(),
                mutating,
                names: vec![webhook.name],
                service,
                resources: resources.collect(),
            });
        }
        facts
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct SliceWire {
    #[serde(default)]
    endpoints: Option<Vec<Endpoint>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Endpoint {
    #[serde(deserialize_with = "or_default")]
    conditions: EndpointConditions,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct EndpointConditions {
    ready: Option<bool>,
}

impl SliceWire {
    /// Whether an address of it takes requests: a missing `ready` is ready.
    pub(super) fn answers(&self) -> bool {
        self.endpoints
            .iter()
            .flatten()
            .any(|endpoint| endpoint.conditions.ready != Some(false))
    }
}

// ---------------------------------------------------------------- the releases

/// The revision of a Helm release an upgrade starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseFact {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// The revision.
    pub revision: u32,
    pub(super) deployed: bool,
}

impl ReleaseFact {
    /// The revision the labels of a Secret of Helm name.
    pub(super) fn of(meta: Meta) -> Option<ReleaseFact> {
        let label = |name: &str| meta.labels.get(name).map(String::as_str);
        if label("owner") != Some("helm") {
            return None;
        }
        Some(ReleaseFact {
            name: label("name").filter(|name| !name.is_empty())?.to_string(),
            revision: label("version")?.parse().ok()?,
            deployed: label("status") == Some("deployed"),
            namespace: meta.namespace?,
        })
    }
}

/// A text of the cluster, safe to show.
pub(super) fn clean(text: &str) -> String {
    display_safe(text).into_owned()
}
