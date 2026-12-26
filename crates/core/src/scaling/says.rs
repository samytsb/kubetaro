//! What Kubernetes writes when Pods do not come, taken apart: the scheduler, the
//! cluster-autoscaler, the admission of a Pod and the controller of the autoscalers. A text
//! that does not read as expected says nothing more than itself.

use kd_api::scaling::{NodeCause, NodeReason, QuotaLine, Refusal};
use kd_api::text::display_safe;

/// The most reasons, or lines of a quota, taken from one message.
const MAX_PARTS: usize = 30;

/// What the scheduler says of a Pod it finds no Node for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct NoNode {
    /// How many Nodes it looked at.
    pub(super) nodes: Option<u32>,
    /// Why each is of no use, the most frequent first.
    pub(super) reasons: Vec<NodeReason>,
}

/// `0/5 nodes are available: 3 Insufficient cpu, 2 node(s) had untolerated taint {a: b}.
/// preemption: …`. What it says of preemption is left out.
pub(super) fn no_node(message: &str) -> NoNode {
    let Some((head, rest)) = message.split_once(" nodes are available: ") else {
        return NoNode::default();
    };
    let nodes = head
        .rsplit_once('/')
        .and_then(|(_, total)| total.trim().parse().ok());
    // What comes after the first sentence is about preemption, and about claims since 1.31.
    let reasons = rest.split_once(". ").map_or(rest, |(reasons, _)| reasons);
    NoNode {
        nodes,
        reasons: node_reasons(reasons),
    }
}

/// `pod didn't trigger scale-up: 2 max node group size reached, 1 Insufficient cpu`: why no
/// group of Nodes is of use.
pub(super) fn not_triggered(message: &str) -> Vec<NodeReason> {
    message
        .split_once(": ")
        .map(|(_, reasons)| node_reasons(reasons))
        .unwrap_or_default()
}

/// `pod triggered scale-up: [{workers 2->3 (max: 5)}]`: the first group that grows.
pub(super) fn triggered_group(message: &str) -> Option<String> {
    let (_, groups) = message.split_once("[{")?;
    let name = groups.split_whitespace().next()?;
    Some(display_safe(name).into_owned())
}

/// `Pod should schedule on: nodeclaim/default-x2k4p, node/…`: the NodeClaim Karpenter keeps
/// for a Pod.
pub(super) fn nominated_claim(message: &str) -> Option<String> {
    let (_, rest) = message.split_once("nodeclaim/")?;
    let name = rest.split([',', ' ']).next()?;
    (!name.is_empty()).then(|| display_safe(name).into_owned())
}

/// Whether Karpenter says that its NodePools can take no more Nodes.
pub(super) fn over_limits(message: &str) -> bool {
    message.contains("exceed limits for nodepool")
        || message.contains("limits have been exhausted for nodepool")
}

/// `3 Insufficient cpu, 2 node(s) had …`: each reason with its count, the same one once.
fn node_reasons(text: &str) -> Vec<NodeReason> {
    let mut parts: Vec<(Option<u32>, String)> = Vec::new();
    for part in text.trim().trim_end_matches('.').split(", ") {
        let counted = part
            .split_once(' ')
            .and_then(|(count, reason)| Some((count.parse::<u32>().ok()?, reason)));
        match (counted, parts.last_mut()) {
            (Some((count, reason)), _) => parts.push((Some(count), reason.to_string())),
            // A comma inside a reason (`max cluster cpu, memory limit reached`).
            (None, Some((_, last))) => {
                last.push_str(", ");
                last.push_str(part);
            }
            (None, None) if part.is_empty() => {}
            (None, None) => parts.push((None, part.to_string())),
        }
    }
    let mut reasons: Vec<NodeReason> = Vec::new();
    for (count, text) in parts.into_iter().take(MAX_PARTS) {
        let (why, detail) = node_cause(&text);
        let same = reasons
            .iter_mut()
            .find(|known| known.why == why && known.detail == detail);
        match same {
            Some(known) => {
                known.count = known
                    .count
                    .zip(count)
                    .map(|(known, more)| known.saturating_add(more));
            }
            None => reasons.push(NodeReason { count, why, detail }),
        }
    }
    reasons.sort_by_key(|reason| std::cmp::Reverse(reason.count));
    reasons
}

/// The texts of the scheduler and of the cluster-autoscaler. The first that is found wins:
/// those of the volumes also speak of affinity.
const CAUSES: [(&str, NodeCause); 25] = [
    ("Too many pods", NodeCause::Pods),
    ("volume node affinity conflict", NodeCause::VolumeZone),
    ("no available volume zone", NodeCause::VolumeZone),
    ("PersistentVolume's node affinity", NodeCause::VolumeZone),
    (
        "available persistent volumes to bind",
        NodeCause::VolumeMissing,
    ),
    ("enough free storage", NodeCause::VolumeMissing),
    ("max volume count", NodeCause::VolumeLimit),
    ("PersistentVolumeClaim", NodeCause::Claim),
    ("persistentvolumeclaim", NodeCause::Claim),
    ("pvc(s)", NodeCause::Claim),
    ("ephemeral volume controller", NodeCause::Claim),
    ("node affinity", NodeCause::NodeAffinity),
    ("node selector", NodeCause::NodeAffinity),
    ("anti-affinity", NodeCause::PodAntiAffinity),
    ("pod affinity", NodeCause::PodAffinity),
    ("topology spread", NodeCause::Spread),
    ("were unschedulable", NodeCause::Cordoned),
    ("free ports", NodeCause::Port),
    ("max node group size reached", NodeCause::GroupMaximum),
    ("in backoff after failed", NodeCause::GroupBackoff),
    ("not ready for scale-up", NodeCause::GroupNotReady),
    ("max cluster", NodeCause::ClusterLimit),
    ("max total nodes", NodeCause::ClusterLimit),
    ("limit reached", NodeCause::ClusterLimit),
    ("taints that the pod", NodeCause::Taint),
];

fn node_cause(text: &str) -> (NodeCause, Option<String>) {
    if let Some(resource) = text.strip_prefix("Insufficient ") {
        return match resource {
            "cpu" => (NodeCause::Cpu, None),
            "memory" => (NodeCause::Memory, None),
            other => (NodeCause::Resource, Some(safe(other))),
        };
    }
    if let Some((_, taint)) = text.split_once("taint {") {
        return (NodeCause::Taint, Some(taint_text(taint)));
    }
    CAUSES
        .iter()
        .find(|(known, _)| text.contains(known))
        .map(|(_, why)| (*why, None))
        .unwrap_or_else(|| (NodeCause::Other, Some(safe(text))))
}

/// `dedicated: gpu}` as kubectl writes a taint: `dedicated=gpu`, or its key alone.
fn taint_text(taint: &str) -> String {
    let taint = taint.trim_end().trim_end_matches('}');
    let (key, value) = taint.split_once(':').unwrap_or((taint, ""));
    match value.trim() {
        "" => safe(key.trim()),
        value => safe(&format!("{}={value}", key.trim())),
    }
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

/// Why the cluster refuses to create a Pod, from the answer of its API.
pub(super) fn refusal(message: &str) -> Refusal {
    if let Some((_, rest)) = message.split_once("exceeded quota: ") {
        return over_quota(rest);
    }
    if let Some((_, rest)) = message.split_once("failed quota: ") {
        return needs_of_quota(rest);
    }
    if let Some(level) = quoted_after(message, "violates PodSecurity ") {
        // `restricted:latest`: the version it is checked against does not matter here.
        let level = level.split(':').next().unwrap_or_default();
        return Refusal::PodSecurity { level: safe(level) };
    }
    let webhook = quoted_after(message, "admission webhook ")
        .or_else(|| quoted_after(message, "failed calling webhook "));
    if let Some(name) = webhook {
        return Refusal::Webhook {
            name: safe(name),
            rules: crate::compliance::refused_by(message),
        };
    }
    if message.contains("error looking up service account")
        && let Some(name) = quoted_after(message, "serviceaccount ")
    {
        return Refusal::ServiceAccount { name: safe(name) };
    }
    let limit_range = [
        "usage per Container is",
        "usage per Pod is",
        "limit to request ratio per",
    ];
    if limit_range.iter().any(|known| message.contains(known)) {
        return Refusal::LimitRange;
    }
    Refusal::Other
}

/// The text between quotes right after `before`.
fn quoted_after<'t>(message: &'t str, before: &str) -> Option<&'t str> {
    let (_, rest) = message.split_once(before)?;
    let (name, _) = rest.strip_prefix('"')?.split_once('"')?;
    (!name.is_empty()).then_some(name)
}

/// `compute, requested: requests.cpu=500m, used: requests.cpu=4, limited: requests.cpu=4`.
fn over_quota(rest: &str) -> Refusal {
    let (quota, rest) = rest.split_once(", requested: ").unwrap_or((rest, ""));
    let (requested, rest) = rest.split_once(", used: ").unwrap_or((rest, ""));
    let (used, limited) = rest.split_once(", limited: ").unwrap_or((rest, ""));
    let value = |list: &str, resource: &str| {
        list.split(',')
            .filter_map(|item| item.trim().split_once('='))
            .find(|(name, _)| *name == resource)
            .map(|(_, value)| safe(value))
            .unwrap_or_default()
    };
    let lines = requested
        .split(',')
        .filter_map(|item| item.trim().split_once('='))
        .take(MAX_PARTS)
        .map(|(resource, requested)| QuotaLine {
            resource: safe(resource),
            requested: safe(requested),
            used: value(used, resource),
            limited: value(limited, resource),
        })
        .collect();
    Refusal::Quota {
        quota: safe(quota.trim()),
        lines,
    }
}

/// `compute: must specify limits.cpu for: app; limits.memory for: app`, or the older
/// `compute: must specify limits.cpu,limits.memory`.
fn needs_of_quota(rest: &str) -> Refusal {
    let (quota, needs) = rest.split_once(": must specify ").unwrap_or((rest, ""));
    let fields = needs
        .split(';')
        .map(|part| part.split(" for:").next().unwrap_or_default())
        .flat_map(|part| part.split(','))
        .map(|field| safe(field.trim()))
        .filter(|field| !field.is_empty())
        .take(MAX_PARTS)
        .collect();
    Refusal::QuotaNeeds {
        quota: safe(quota.trim()),
        fields,
    }
}

/// A container without the request a percentage is counted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MissingRequest {
    pub(super) resource: String,
    pub(super) container: String,
    pub(super) pod: Option<String>,
}

/// `missing request for cpu in container app of Pod web-7d9f`.
pub(super) fn missing_request(message: &str) -> Option<MissingRequest> {
    let (_, rest) = message.split_once("missing request for ")?;
    let mut words = rest.split_whitespace();
    let resource = words.next()?;
    let mut after = |before: &[&str]| {
        for expected in before {
            if words.next()? != *expected {
                return None;
            }
        }
        words
            .next()
            .map(|word| safe(word.trim_end_matches([',', ':'])))
    };
    Some(MissingRequest {
        resource: safe(resource),
        container: after(&["in", "container"]).unwrap_or_default(),
        pod: after(&["of", "Pod"]),
    })
}

#[cfg(test)]
mod tests {
    use kd_api::compliance::PolicyTool;

    use super::*;

    fn reason(count: u32, why: NodeCause, detail: Option<&str>) -> NodeReason {
        NodeReason {
            count: Some(count),
            why,
            detail: detail.map(str::to_string),
        }
    }

    #[test]
    fn the_scheduler_says_why_each_node_is_of_no_use() {
        let said = no_node(
            "0/9 nodes are available: 1 Insufficient memory, 1 node(s) had untolerated taint \
             {node.kubernetes.io/not-ready: }, 2 node(s) had untolerated taint {dedicated: \
             gpu}, 5 Insufficient cpu. preemption: 0/9 nodes are available: 9 No preemption \
             victims found for incoming pod.",
        );
        assert_eq!(said.nodes, Some(9));
        assert_eq!(
            said.reasons,
            [
                reason(5, NodeCause::Cpu, None),
                reason(2, NodeCause::Taint, Some("dedicated=gpu")),
                reason(1, NodeCause::Memory, None),
                reason(1, NodeCause::Taint, Some("node.kubernetes.io/not-ready")),
            ]
        );
    }

    #[test]
    fn each_text_of_the_scheduler_has_its_cause() {
        for (text, why) in [
            ("Too many pods", NodeCause::Pods),
            (
                "node(s) didn't match Pod's node affinity/selector",
                NodeCause::NodeAffinity,
            ),
            (
                "node(s) didn't match pod affinity rules",
                NodeCause::PodAffinity,
            ),
            (
                "node(s) didn't match pod anti-affinity rules",
                NodeCause::PodAntiAffinity,
            ),
            (
                "node(s) didn't satisfy existing pods anti-affinity rules",
                NodeCause::PodAntiAffinity,
            ),
            (
                "node(s) didn't match pod topology spread constraints (missing required label)",
                NodeCause::Spread,
            ),
            ("node(s) were unschedulable", NodeCause::Cordoned),
            (
                "node(s) had volume node affinity conflict",
                NodeCause::VolumeZone,
            ),
            (
                "node(s) didn't find available persistent volumes to bind",
                NodeCause::VolumeMissing,
            ),
            ("node(s) exceed max volume count", NodeCause::VolumeLimit),
            (
                "node(s) didn't have free ports for the requested pod ports",
                NodeCause::Port,
            ),
            (
                "node(s) had taints that the pod didn't tolerate",
                NodeCause::Taint,
            ),
        ] {
            let said = no_node(&format!("0/3 nodes are available: 3 {text}."));
            assert_eq!(said.reasons, [reason(3, why, None)], "{text}");
        }
    }

    #[test]
    fn a_reason_about_the_pod_itself_has_no_count_and_an_unknown_one_keeps_its_text() {
        let said = no_node(
            "0/3 nodes are available: pod has unbound immediate PersistentVolumeClaims. \
             preemption: 0/3 nodes are available: 3 Preemption is not helpful for scheduling.",
        );
        assert_eq!(said.reasons[0].count, None);
        assert_eq!(said.reasons[0].why, NodeCause::Claim);
        let said = no_node("0/3 nodes are available: 3 node(s) are on a break.");
        assert_eq!(
            said.reasons,
            [reason(3, NodeCause::Other, Some("node(s) are on a break"))]
        );
        assert_eq!(no_node("something else"), NoNode::default());
    }

    #[test]
    fn the_cluster_autoscaler_says_why_no_group_is_of_use() {
        let reasons = not_triggered(
            "pod didn't trigger scale-up: 1 max cluster cpu, memory limit reached, 2 max node \
             group size reached, 1 Insufficient nvidia.com/gpu",
        );
        assert_eq!(
            reasons,
            [
                reason(2, NodeCause::GroupMaximum, None),
                reason(1, NodeCause::ClusterLimit, None),
                reason(1, NodeCause::Resource, Some("nvidia.com/gpu")),
            ]
        );
        assert_eq!(not_triggered("pod didn't trigger scale-up"), []);
        assert_eq!(
            triggered_group("pod triggered scale-up: [{workers-a 2->3 (max: 5)}]").as_deref(),
            Some("workers-a")
        );
        assert_eq!(
            nominated_claim("Pod should schedule on: nodeclaim/default-x2k4p, node/n1").as_deref(),
            Some("default-x2k4p")
        );
    }

    #[test]
    fn a_refused_pod_says_who_refuses_it() {
        let quota = refusal(
            "pods \"web-1\" is forbidden: exceeded quota: compute, requested: \
             requests.cpu=500m,pods=1, used: requests.cpu=4,pods=8, limited: \
             requests.cpu=4,pods=8",
        );
        let Refusal::Quota { quota, lines } = quota else {
            panic!("not a quota: {quota:?}");
        };
        assert_eq!(quota, "compute");
        assert_eq!(
            lines[0],
            QuotaLine {
                resource: "requests.cpu".to_string(),
                requested: "500m".to_string(),
                used: "4".to_string(),
                limited: "4".to_string(),
            }
        );
        assert_eq!(lines.len(), 2);
        for message in [
            "pods \"w\" is forbidden: failed quota: compute: must specify limits.cpu for: app; \
             limits.memory for: app",
            "pods \"w\" is forbidden: failed quota: compute: must specify \
             limits.cpu,limits.memory",
        ] {
            assert_eq!(
                refusal(message),
                Refusal::QuotaNeeds {
                    quota: "compute".to_string(),
                    fields: vec!["limits.cpu".to_string(), "limits.memory".to_string()],
                },
                "{message}"
            );
        }
        assert_eq!(
            refusal(
                "pods \"w\" is forbidden: violates PodSecurity \"restricted:latest\": \
                 allowPrivilegeEscalation != false"
            ),
            Refusal::PodSecurity {
                level: "restricted".to_string()
            }
        );
        for message in [
            "admission webhook \"policy.example.com\" denied the request: no",
            "Internal error occurred: failed calling webhook \"policy.example.com\": timeout",
        ] {
            assert_eq!(
                refusal(message),
                Refusal::Webhook {
                    name: "policy.example.com".to_string(),
                    rules: Vec::new(),
                }
            );
        }
        // The rule that refused is named: "Why?" opens it.
        let constraint = "Error creating: admission webhook \"validation.gatekeeper.sh\" denied \
                          the request: [allowed-registries] container <web> has an invalid image";
        let Refusal::Webhook { rules, .. } = refusal(constraint) else {
            panic!("a webhook");
        };
        assert_eq!(rules.len(), 1);
        assert_eq!(
            (rules[0].tool, rules[0].name.as_str()),
            (PolicyTool::Gatekeeper, "allowed-registries")
        );
        assert_eq!(
            refusal(
                "pods \"w\" is forbidden: error looking up service account shop/web: \
                 serviceaccount \"web\" not found"
            ),
            Refusal::ServiceAccount {
                name: "web".to_string()
            }
        );
        assert_eq!(
            refusal("maximum cpu usage per Container is 1, but limit is 2"),
            Refusal::LimitRange
        );
        assert_eq!(refusal("no idea"), Refusal::Other);
    }

    #[test]
    fn a_missing_request_names_its_container() {
        let found = missing_request(
            "the HPA was unable to compute the replica count: failed to get cpu utilization: \
             missing request for cpu in container app of Pod web-7d9f",
        );
        assert_eq!(
            found,
            Some(MissingRequest {
                resource: "cpu".to_string(),
                container: "app".to_string(),
                pod: Some("web-7d9f".to_string()),
            })
        );
        let older = missing_request("missing request for memory").expect("the older text");
        assert_eq!((older.container.as_str(), older.pod), ("", None));
        assert_eq!(missing_request("no metrics returned"), None);
    }
}
