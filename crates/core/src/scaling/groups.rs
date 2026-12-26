//! The groups of Nodes that can grow: the status the cluster-autoscaler writes in its
//! ConfigMap, and the NodePools and the NodeClaims of Karpenter.

use kd_api::deletion::Said;
use kd_api::scaling::{GroupLimit, MAX_NODE_GROUPS, NodeGroup, NodeStep, node_pools};
use kd_api::text::display_safe;
use kd_api::{Kind, ObjectKey, UnixMillis};
use serde_json::Value;

use super::clean::{Hidden, time_of};
use super::read::{condition, conditions, status_of};
use crate::model::quantity::Share;
use crate::reach::text;

/// The groups in the `status` of the ConfigMap `cluster-autoscaler-status`: YAML since 1.30,
/// a text of its own before. Nothing else of it is kept.
pub(super) fn autoscaler_groups(status: &str) -> Vec<NodeGroup> {
    let yaml = serde_saphyr::from_str::<Value>(status).ok();
    let groups = yaml
        .as_ref()
        .and_then(|status| status.get("nodeGroups"))
        .and_then(Value::as_array);
    match groups {
        Some(groups) => groups
            .iter()
            .take(MAX_NODE_GROUPS)
            .filter_map(yaml_group)
            .collect(),
        None => text_groups(status),
    }
}

fn number(object: &Value, pointer: &str) -> Option<u32> {
    let found = object.pointer(pointer)?.as_u64()?;
    u32::try_from(found).ok()
}

fn yaml_group(group: &Value) -> Option<NodeGroup> {
    let nodes = number(group, "/health/cloudProviderTarget");
    let maximum = number(group, "/health/maxSize");
    let status = text(group, "/scaleUp/status").unwrap_or_default();
    let message = group
        .pointer("/scaleUp/backoffInfo/errorMessage")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Some(NodeGroup {
        name: text(group, "/name")?,
        key: None,
        full: is_full(nodes, maximum),
        nodes,
        maximum,
        limits: Vec::new(),
        said: is_stopped(&status).then(|| Said {
            source: "scaleUp".to_string(),
            reason: text(group, "/scaleUp/backoffInfo/errorCode").unwrap_or(status),
            message: Hidden::default().clean(message),
            at: time_of(group, &["/scaleUp/lastTransitionTime"]),
        }),
    })
}

/// Whether the cluster-autoscaler adds nothing to a group whose scale-up is `status`.
fn is_stopped(status: &str) -> bool {
    matches!(status, "Backoff" | "Unhealthy")
}

fn is_full(nodes: Option<u32>, maximum: Option<u32>) -> bool {
    nodes
        .zip(maximum)
        .is_some_and(|(nodes, maximum)| nodes >= maximum)
}

/// The text before 1.30: `Name:`, then `Health: … cloudProviderTarget=3 (minSize=1,
/// maxSize=3)`, then `ScaleUp: Backoff (…)`.
fn text_groups(status: &str) -> Vec<NodeGroup> {
    let Some((_, groups)) = status.split_once("NodeGroups:") else {
        return Vec::new();
    };
    let value = |line: &str, name: &str| {
        let (_, rest) = line.split_once(name)?;
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().ok()
    };
    let mut found: Vec<NodeGroup> = Vec::new();
    for line in groups.lines() {
        let Some((field, rest)) = line.trim().split_once(':') else {
            continue;
        };
        let rest = rest.trim();
        if field == "Name" {
            if found.len() == MAX_NODE_GROUPS {
                break;
            }
            found.push(NodeGroup {
                name: display_safe(rest).into_owned(),
                key: None,
                full: false,
                nodes: None,
                maximum: None,
                limits: Vec::new(),
                said: None,
            });
            continue;
        }
        let Some(group) = found.last_mut() else {
            continue;
        };
        if field == "Health" {
            group.nodes = value(rest, "cloudProviderTarget=");
            group.maximum = value(rest, "maxSize=");
            group.full = is_full(group.nodes, group.maximum);
        }
        let status = rest.split_whitespace().next().unwrap_or_default();
        if field == "ScaleUp" && is_stopped(status) {
            group.said = Some(Said {
                source: "ScaleUp".to_string(),
                reason: status.to_string(),
                message: String::new(),
                at: None,
            });
        }
    }
    found
}

/// A NodePool of Karpenter: its limits, what it uses, and what is wrong with it.
pub(super) fn pool(pool: &Value) -> Option<NodeGroup> {
    let name = text(pool, "/metadata/name")?;
    let limits: Vec<GroupLimit> = pool
        .pointer("/spec/limits")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(resource, limit)| GroupLimit {
            resource: display_safe(resource).into_owned(),
            used: pool
                .pointer("/status/resources")
                .and_then(|used| used.get(resource))
                .map(quantity)
                .unwrap_or_else(|| "0".to_string()),
            limit: quantity(limit),
        })
        .collect();
    let failing = conditions(pool)
        .filter(|condition| status_of(condition) == Some(false))
        // `Ready` repeats the one that fails.
        .min_by_key(|condition| condition.get("type").and_then(Value::as_str) == Some("Ready"));
    Some(NodeGroup {
        key: Some(ObjectKey::cluster(Kind::Resource(node_pools()), &name)),
        full: limits
            .iter()
            .filter_map(|line| Share::of(&line.used, &line.limit)?.permille())
            .any(|permille| permille >= 1_000),
        nodes: limits
            .iter()
            .find(|line| line.resource == "nodes")
            .and_then(|line| line.used.parse().ok()),
        maximum: limits
            .iter()
            .find(|line| line.resource == "nodes")
            .and_then(|line| line.limit.parse().ok()),
        limits,
        said: failing.map(|condition| Hidden::default().said(condition)),
        name,
    })
}

/// A quantity, which YAML may have made a number.
fn quantity(value: &Value) -> String {
    match value.as_str() {
        Some(text) => display_safe(text).into_owned(),
        None => value.to_string(),
    }
}

/// A NodeClaim of Karpenter that is not a Node ready for Pods yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Claim {
    pub(super) name: String,
    pub(super) created_at: Option<UnixMillis>,
    /// The first step it has not passed; `None`: it is ready.
    pub(super) step: Option<NodeStep>,
    /// What it says of that step.
    pub(super) said: Option<Said>,
}

/// The steps of a NodeClaim, in their order.
const CLAIM_STEPS: [(&str, NodeStep); 3] = [
    ("Launched", NodeStep::Launch),
    ("Registered", NodeStep::Register),
    ("Initialized", NodeStep::Initialize),
];

pub(super) fn claim(claim: &Value) -> Option<Claim> {
    let stops = CLAIM_STEPS.iter().find(|(name, _)| {
        condition(claim, name).is_none_or(|condition| status_of(condition) != Some(true))
    });
    Some(Claim {
        name: text(claim, "/metadata/name")?,
        created_at: time_of(claim, &["/metadata/creationTimestamp"]),
        step: stops.map(|(_, step)| *step),
        said: stops
            .and_then(|(name, _)| condition(claim, name))
            .map(|condition| Hidden::default().said(condition)),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_status_of_the_cluster_autoscaler_is_read_in_both_forms() {
        let yaml = "time: 2026-12-26 10:00:00\nautoscalerStatus: Running\nnodeGroups:\n- name: \
                    workers-a\n  health:\n    status: Healthy\n    cloudProviderTarget: 3\n    \
                    minSize: 1\n    maxSize: 3\n  scaleUp:\n    status: NoActivity\n- name: \
                    workers-b\n  health:\n    cloudProviderTarget: 1\n    maxSize: 5\n  \
                    scaleUp:\n    status: Backoff\n    backoffInfo:\n      errorCode: \
                    QUOTA_EXCEEDED\n      errorMessage: no more machines\n";
        let text = "Cluster-autoscaler status at 2026-12-26:\nCluster-wide:\n  Health:      \
                    Healthy (ready=4)\nNodeGroups:\n  Name:        workers-a\n  Health:      \
                    Healthy (ready=3 cloudProviderTarget=3 (minSize=1, maxSize=3))\n  ScaleUp:  \
                    \x20 NoActivity (ready=3)\n\n  Name:        workers-b\n  Health:      Healthy \
                    (ready=1 cloudProviderTarget=1 (minSize=1, maxSize=5))\n  ScaleUp:     \
                    Backoff (ready=1)\n";
        for (status, reason) in [(yaml, "QUOTA_EXCEEDED"), (text, "Backoff")] {
            let groups = autoscaler_groups(status);
            assert_eq!(groups.len(), 2, "{status}");
            assert_eq!(groups[0].name, "workers-a");
            assert!(groups[0].full && groups[0].said.is_none());
            assert_eq!((groups[1].nodes, groups[1].maximum), (Some(1), Some(5)));
            let said = groups[1].said.as_ref().expect("a backoff");
            assert_eq!(said.reason, reason);
        }
        assert_eq!(autoscaler_groups("nothing known"), []);
    }

    #[test]
    fn a_pool_at_its_limit_is_full_and_a_claim_stops_at_its_first_step() {
        let full = pool(&json!({
            "metadata": {"name": "default"},
            "spec": {"limits": {"cpu": "100", "memory": "400Gi"}},
            "status": {"resources": {"cpu": "100", "memory": "200Gi"},
                "conditions": [{"type": "Ready", "status": "True"}]},
        }))
        .expect("a pool");
        assert!(full.full && full.said.is_none());
        let free = pool(&json!({
            "metadata": {"name": "spot"},
            "spec": {"limits": {"cpu": 100}},
            "status": {"resources": {"cpu": "99500m"}, "conditions": [
                {"type": "Ready", "status": "False", "reason": "UnhealthyDependents"},
                {"type": "NodeClassReady", "status": "False", "reason": "NotFound"},
            ]},
        }))
        .expect("a pool");
        assert!(!free.full);
        assert_eq!(free.said.expect("what is wrong").source, "NodeClassReady");
        let stuck = claim(&json!({
            "metadata": {"name": "default-x2k4p", "creationTimestamp": "2026-12-26T10:00:00Z"},
            "status": {"conditions": [
                {"type": "Launched", "status": "True"},
                {"type": "Registered", "status": "Unknown", "reason": "NodeNotFound"},
            ]},
        }))
        .expect("a claim");
        assert_eq!(stuck.step, Some(NodeStep::Register));
        assert_eq!(stuck.said.expect("its condition").reason, "NodeNotFound");
    }
}
