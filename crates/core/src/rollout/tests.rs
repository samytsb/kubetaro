//! What changes between two templates, and the selector of the list.

use serde_json::{Value, json};

use super::{label_selector, template_changes};

/// The changes as `path: before -> after`.
fn changes(before: Value, after: Value) -> Vec<String> {
    let (changes, more) = template_changes(&before, &after);
    assert_eq!(more, 0);
    changes
        .into_iter()
        .map(|change| {
            let side = |value: Option<String>| value.unwrap_or_else(|| "none".to_string());
            format!(
                "{}: {} -> {}",
                change.path,
                side(change.before),
                side(change.after)
            )
        })
        .collect()
}

#[test]
fn the_entries_of_a_list_are_matched_by_their_name() {
    let before = json!({"metadata": {"labels": {"app": "api"}}, "spec": {
        "containers": [
            {"name": "api", "image": "api:2", "env": [
                {"name": "LOG_LEVEL", "value": "info"}, {"name": "OLD", "value": "1"}]},
            {"name": "proxy", "image": "envoy:1"},
        ],
    }});
    let after = json!({"metadata": {"labels": {"app": "api", "app.io/tier": "web"}}, "spec": {
        "containers": [
            {"name": "api", "image": "api:1", "env": [
                {"name": "LOG_LEVEL", "value": "debug"}]},
            {"name": "agent", "image": "agent:7"},
        ],
        "nodeSelector": {"zone": "a"},
    }});
    assert_eq!(
        changes(before, after),
        [
            "metadata.labels[\"app.io/tier\"]: none -> web",
            "spec.containers[api].env[LOG_LEVEL].value: info -> debug",
            "spec.containers[api].env[OLD]: {\"name\":\"OLD\",\"value\":\"1\"} -> none",
            "spec.containers[api].image: api:2 -> api:1",
            "spec.containers[proxy]: {\"image\":\"envoy:1\",\"name\":\"proxy\"} -> none",
            "spec.containers[agent]: none -> {\"image\":\"agent:7\",\"name\":\"agent\"}",
            "spec.nodeSelector: none -> {\"zone\":\"a\"}",
        ]
    );
}

#[test]
fn a_list_without_names_or_in_another_order_is_one_change() {
    let args = |args: Value| json!({"spec": {"containers": [{"name": "api", "args": args}]}});
    assert_eq!(
        changes(args(json!(["-v"])), args(json!(["-v", "-x"]))),
        ["spec.containers[api].args: [\"-v\"] -> [\"-v\",\"-x\"]"]
    );
    let swapped = changes(
        json!({"env": [{"name": "A"}, {"name": "B"}]}),
        json!({"env": [{"name": "B"}, {"name": "A"}]}),
    );
    assert_eq!(swapped.len(), 1, "{swapped:?}");
    // One that changes does not hide that they moved; one that is new or goes moves nothing.
    let env = |entries: &[(&str, &str)]| {
        let entries = entries.iter();
        let entries = entries.map(|(name, value)| json!({"name": name, "value": value}));
        json!({"env": entries.collect::<Vec<_>>()})
    };
    let paths = |before: Value, after: Value| -> Vec<String> {
        let changes = template_changes(&before, &after).0.into_iter();
        changes.map(|change| change.path).collect()
    };
    let before = env(&[("A", "1"), ("B", "2"), ("C", "3")]);
    assert_eq!(
        paths(before.clone(), env(&[("B", "2"), ("A", "9"), ("C", "3")])),
        ["env[A].value", "env"]
    );
    assert_eq!(
        paths(before, env(&[("D", "4"), ("A", "1"), ("C", "3")])),
        ["env[B]", "env[D]"]
    );
    // Two entries of the same name are told apart by the next field.
    assert_eq!(
        changes(
            json!({"volumeMounts": [{"name": "data", "mountPath": "/a"},
                {"name": "data", "mountPath": "/b"}]}),
            json!({"volumeMounts": [{"name": "data", "mountPath": "/a", "readOnly": true},
                {"name": "data", "mountPath": "/b"}]}),
        ),
        ["volumeMounts[/a].readOnly: none -> true"]
    );
    assert!(changes(json!({"a": 1}), json!({"a": 1})).is_empty());
}

#[test]
fn the_selector_of_the_list_is_the_one_of_the_deployment() {
    assert_eq!(
        label_selector(&json!({
            "matchLabels": {"app": "api", "tier": "web"},
            "matchExpressions": [
                {"key": "env", "operator": "In", "values": ["a", "b"]},
                {"key": "zone", "operator": "NotIn", "values": ["c"]},
                {"key": "team", "operator": "Exists"},
                {"key": "canary", "operator": "DoesNotExist"},
            ],
        }))
        .as_deref(),
        Some("app=api,tier=web,env in (a,b),zone notin (c),team,!canary")
    );
    // An empty selector would list every ReplicaSet of the namespace.
    assert_eq!(label_selector(&json!({})), None);
    let unknown = json!({"matchExpressions": [{"key": "a", "operator": "Gt", "values": ["1"]}]});
    assert_eq!(label_selector(&unknown), None);
}
