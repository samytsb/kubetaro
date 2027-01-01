//! What is read of an Application: both shapes of its status (the health of each resource
//! written there, or kept elsewhere), one source and several, and nothing of what can hold
//! a password. The requests are in `tests/engine/application.rs`.

use kd_api::ResourceId;
use kd_api::key::Kind;
use serde_json::{Value, json};

use super::*;

/// A cluster that serves the Deployments and the ConfigMaps.
fn served(group: &str, kind: &str, namespace: Option<&str>, name: &str) -> Option<ObjectKey> {
    let plural = match (group, kind) {
        ("apps", "Deployment") => "deployments",
        ("", "ConfigMap") => "configmaps",
        _ => return None,
    };
    let kind = Kind::Resource(ResourceId::of(group, plural));
    Some(ObjectKey::namespaced(kind, namespace?, name))
}

fn status(resource: Value) -> Value {
    json!({
        "spec": {"destination": {"server": "https://kubernetes.default.svc"}},
        "status": {"resources": [resource]},
    })
}

/// The Application of a cluster with Argo CD 2: the health is in each resource.
fn inline() -> Value {
    json!({
        "spec": {
            "destination": {"server": "https://kubernetes.default.svc", "namespace": "shop"},
            "revisionHistoryLimit": 5,
        },
        "status": {
            "reconciledAt": "2026-12-25T09:30:00Z",
            "resources": [
                {"version": "v1", "kind": "Service", "namespace": "shop", "name": "web",
                    "status": "Synced", "health": {"status": "Healthy"}},
                {"version": "v1", "kind": "ConfigMap", "namespace": "shop", "name": "old",
                    "status": "OutOfSync", "requiresPruning": true},
                {"group": "apps", "version": "v1", "kind": "Deployment", "namespace": "shop",
                    "name": "web", "status": "Synced",
                    "health": {"status": "Degraded", "message": "too slow\u{202E}"}},
                {"group": "batch", "kind": "Job", "namespace": "shop", "name": "migrate",
                    "hook": true},
                {"group": "apps", "kind": "Deployment", "namespace": "shop", "name": "api",
                    "status": "Synced", "health": {"status": "Progressing"}},
                {"kind": "ConfigMap", "namespace": "shop"},
            ],
        },
    })
}

#[test]
fn what_drifts_comes_first_and_opens() {
    let read = depth(&inline(), &served);
    let names: Vec<(&str, &str, Severity, bool)> = read
        .resources
        .iter()
        .map(|resource| {
            (
                resource.kind.as_str(),
                resource.name.as_str(),
                resource.severity(),
                resource.key.is_some(),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("Deployment", "web", Severity::Failing, true),
            ("ConfigMap", "old", Severity::Warning, true),
            ("Deployment", "api", Severity::Progressing, true),
            // A kind this cluster does not serve has no link.
            ("Job", "migrate", Severity::Unknown, false),
            ("Service", "web", Severity::Healthy, false),
        ],
        "the entry without a name is not one"
    );
    assert_eq!(read.resources[0].message.as_deref(), Some("too slow"));
    assert!(read.resources[1].dropped && !read.resources[1].hook);
    assert!(read.resources[3].hook && read.resources[3].sync.is_none());
    assert!(read.health_written && read.other_cluster.is_none() && !read.auto_sync);
    assert_eq!(read.compared_at, Some(1_798_191_000_000));
    assert_eq!((read.kept, read.more_resources), (5, 0));
}

/// The tab "Resources" says what the list and the sentence say: no token, no address with its
/// password.
#[test]
fn the_message_of_a_resource_loses_its_tokens() {
    let read = depth(
        &status(json!({
            "group": "apps", "kind": "Deployment", "namespace": "shop", "name": "web",
            "status": "Synced", "health": {"status": "Degraded", "message":
                "git https://bot:witness@git.example.com/x.git?a=1: Bearer kd-witness-token"},
        })),
        &served,
    );
    let message = read.resources[0].message.as_deref().expect("a message");
    assert!(
        message.starts_with("git https://git.example.com/x.git"),
        "{message}"
    );
    assert!(message.ends_with("[redacted]"), "{message}");
    assert!(!message.contains("witness"), "{message}");
}

/// Argo CD 3 keeps the health elsewhere: an old one left in the status is not read.
#[test]
fn a_health_kept_elsewhere_is_not_known() {
    let mut application = inline();
    application["status"]["resourceHealthSource"] = json!("appTree");
    let read = depth(&application, &served);
    assert!(!read.health_written);
    assert!(
        read.resources
            .iter()
            .all(|resource| resource.health.is_none() && resource.message.is_none())
    );
    assert!(
        read.resources
            .iter()
            .all(|resource| resource.severity() != Severity::Healthy)
    );
    // The sync still says what drifts.
    assert_eq!(read.resources[0].name, "old");
    assert_eq!(read.resources[0].severity(), Severity::Warning);
}

#[test]
fn the_objects_of_another_cluster_do_not_open() {
    let resource = json!({"kind": "ConfigMap", "namespace": "shop", "name": "web"});
    let at = |destination: Value| {
        let mut application = status(resource.clone());
        application["spec"]["destination"] = destination;
        let read = depth(&application, &served);
        assert_eq!(
            read.resources[0].key.is_none(),
            read.other_cluster.is_some()
        );
        read.other_cluster
    };
    for here in [
        json!({"name": "in-cluster"}),
        json!({"server": "https://kubernetes.default.svc"}),
        json!({"server": "https://kubernetes.default.svc.cluster.local:443/"}),
    ] {
        assert_eq!(at(here.clone()), None, "{here}");
    }
    assert_eq!(
        at(json!({"name": "prod-eu-west"})).as_deref(),
        Some("prod-eu-west")
    );
    assert_eq!(
        at(json!({"server": "https://bot:s3cret@203.0.113.7:6443"})).as_deref(),
        Some("https://203.0.113.7:6443")
    );
}

#[test]
fn argo_cd_syncs_by_itself_unless_it_is_turned_off() {
    for (policy, by_itself) in [
        (json!({}), false),
        (json!({"automated": null}), false),
        (json!({"automated": {}}), true),
        (json!({"automated": {"prune": true}}), true),
        (json!({"automated": {"enabled": true}}), true),
        // Since Argo CD 3.1.
        (
            json!({"automated": {"enabled": false, "prune": true}}),
            false,
        ),
    ] {
        let application = json!({"spec": {"syncPolicy": policy}});
        assert_eq!(syncs_by_itself(&application), by_itself, "{policy}");
    }
}

#[test]
fn the_history_says_when_by_whom_and_from_where() {
    let application = json!({
        "status": {"history": [
            {"id": 3, "revision": "aaa", "deployedAt": "2026-12-22T10:00:00Z"},
            {"id": 4, "revision": "1.4.0", "deployStartedAt": "2026-12-23T10:00:00Z",
                "deployedAt": "2026-12-23T10:01:12Z",
                "initiatedBy": {"username": "jane@example.com"},
                "source": {"repoURL": "https://charts.example.com", "chart": "shop",
                    "targetRevision": "1.x",
                    "helm": {"parameters": [{"name": "db.password", "value": "s3cret"}]}}},
            {"id": 5, "revisions": ["bbb", "ccc"], "deployedAt": "2026-12-24T10:00:00Z",
                "deployStartedAt": "2026-12-24T11:00:00Z",
                "initiatedBy": {"automated": true},
                "source": {"repoURL": ""},
                "sources": [
                    {"repoURL": "https://bot:s3cret@git.example.com/shop.git", "path": "deploy",
                        "plugin": {"env": [{"name": "TOKEN", "value": "s3cret"}]}},
                    {"repoURL": "https://git.example.com/values.git", "ref": "values",
                        "helm": {"values": ""}},
                ]},
            {"revision": "no number"},
        ]},
    });
    let read = depth(&application, &served);
    let ids: Vec<(u64, bool)> = read
        .versions
        .iter()
        .map(|version| (version.id, version.current))
        .collect();
    assert_eq!(ids, [(5, true), (4, false), (3, false)]);
    let [several, one, old] = read.versions.as_slice() else {
        panic!("{:?}", read.versions);
    };
    assert!(several.automated && several.by.is_none());
    // A clock that went back gives no duration.
    assert_eq!(several.took_ms, None);
    assert_eq!(
        several.sources,
        [
            VersionSource {
                repository: "https://git.example.com/shop.git".to_string(),
                path: Some("deploy".to_string()),
                revision: Some("bbb".to_string()),
                settings: Some("plugin".to_string()),
                ..VersionSource::default()
            },
            VersionSource {
                repository: "https://git.example.com/values.git".to_string(),
                revision: Some("ccc".to_string()),
                ..VersionSource::default()
            },
        ]
    );
    assert_eq!(one.took_ms, Some(72_000));
    assert_eq!(one.by.as_deref(), Some("jane@example.com"));
    assert_eq!(one.sources[0].chart.as_deref(), Some("shop"));
    assert_eq!(one.sources[0].revision.as_deref(), Some("1.4.0"));
    assert_eq!(one.sources[0].settings.as_deref(), Some("Helm"));
    assert!(old.sources.is_empty(), "an old Argo CD kept no source");
    assert_eq!(read.kept, 10);
    // Neither a password of a source, nor the name of a parameter, leaves the module.
    let said = serde_json::to_string(&read).expect("JSON");
    for hidden in ["s3cret", "db.password", "TOKEN"] {
        assert!(!said.contains(hidden), "{hidden}: {said}");
    }
}

#[test]
fn long_lists_are_cut_and_counted() {
    let resources: Vec<Value> = (0..MAX_RESOURCES + 7)
        .map(|index| {
            let drifts = index == MAX_RESOURCES + 6;
            json!({"kind": "ConfigMap", "namespace": "shop", "name": format!("c{index:05}"),
                "status": if drifts { "OutOfSync" } else { "Synced" }})
        })
        .collect();
    let history: Vec<Value> = (0..MAX_VERSIONS + 3)
        .map(|index| json!({"id": index}))
        .collect();
    let application = json!({"status": {"resources": resources, "history": history}});
    let read = depth(&application, &served);
    assert_eq!(
        (read.resources.len(), read.more_resources),
        (MAX_RESOURCES, 7)
    );
    assert_eq!(read.resource_count(), MAX_RESOURCES + 7);
    // The one that drifts is kept, first, whatever its place in the status.
    assert_eq!(read.resources[0].sync.as_deref(), Some("OutOfSync"));
    assert_eq!((read.versions.len(), read.more_versions), (MAX_VERSIONS, 3));
    assert!(read.versions[0].current);
}
