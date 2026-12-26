//! The hooks of the "Workloads" group: severity from `Table` cells, summary fields
//! from objects, and relations from a fixture state.

use kd_api::resources::{CellValue, ColumnDef, ColumnType, KindList, RelationKind, ResourceKind};
use kd_api::rows::Severity;
use kd_core::kinds::{KindEnricher, RelationContext, RowCells, WorkloadKinds, builtin_kinds};
use kd_core::model::fixture::StateFixture;
use kd_core::model::pod_index::PodIndex;
use serde_json::json;

fn kind(plural: &str) -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(|kind| kind.plural == plural)
        .unwrap_or_else(|| panic!("{plural} is a builtin kind"))
}

fn columns(names: &[&str]) -> Vec<ColumnDef> {
    names
        .iter()
        .map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        })
        .collect()
}

fn severity(plural: &str, names: &[&str], cells: Vec<CellValue>) -> Severity {
    let columns = columns(names);
    WorkloadKinds.severity(
        &kind(plural),
        RowCells {
            columns: &columns,
            cells: &cells,
            now: None,
        },
    )
}

fn text(value: &str) -> CellValue {
    CellValue::Text(value.to_string())
}

#[test]
fn severity_comes_from_availability_and_status() {
    let deployment = ["Name", "Ready", "Up-to-date", "Available"];
    let row = |ready: &str, available: i64| {
        vec![
            text("web"),
            text(ready),
            CellValue::Integer(3),
            CellValue::Integer(available),
        ]
    };
    assert_eq!(
        severity("deployments", &deployment, row("3/3", 3)),
        Severity::Healthy
    );
    assert_eq!(
        severity("deployments", &deployment, row("2/3", 2)),
        Severity::Warning
    );
    assert_eq!(
        severity("deployments", &deployment, row("0/3", 0)),
        Severity::Failing
    );
    assert_eq!(
        severity("deployments", &deployment, row("0/0", 0)),
        Severity::Unknown
    );

    // An old revision, at zero by design, is not above the ones that work.
    let replica_set = |desired: i64, ready: i64| {
        severity(
            "replicasets",
            &["Name", "Desired", "Current", "Ready"],
            vec![
                text("web-54bc594d6f"),
                CellValue::Integer(desired),
                CellValue::Integer(desired),
                CellValue::Integer(ready),
            ],
        )
    };
    assert_eq!(replica_set(0, 0), Severity::Healthy);
    assert_eq!(replica_set(1, 0), Severity::Failing);
    assert_eq!(replica_set(1, 1), Severity::Healthy);

    assert_eq!(
        severity(
            "statefulsets",
            &["Name", "Ready"],
            vec![text("db"), text("1/3")]
        ),
        Severity::Warning
    );
    assert_eq!(
        severity(
            "jobs",
            &["Name", "Status", "Completions"],
            vec![text("report"), text("Failed"), text("0/1")]
        ),
        Severity::Failing
    );
    assert_eq!(
        severity(
            "jobs",
            &["Name", "Completions"],
            vec![text("report"), text("1/1")]
        ),
        Severity::Healthy
    );
    assert_eq!(
        severity(
            "cronjobs",
            &["Name", "Suspend"],
            vec![text("backup"), text("True")]
        ),
        Severity::Warning
    );
}

fn field_value(fields: &[kd_api::resources::SummaryField], label: &str) -> Option<String> {
    fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.clone())
}

#[test]
fn deployment_and_job_summaries_read_the_object() {
    let deployment = json!({
        "metadata": {"name": "web", "namespace": "shop"},
        "spec": {
            "replicas": 4,
            "strategy": {"type": "RollingUpdate", "rollingUpdate": {"maxSurge": 1}},
            "selector": {"matchLabels": {"app": "web"}},
            "template": {"spec": {"containers": [{"name": "web", "image": "nginx:1.27"}]}}
        },
        "status": {"updatedReplicas": 4, "readyReplicas": 3, "availableReplicas": 3}
    });
    let fields = WorkloadKinds.summary_fields(&kind("deployments"), &deployment);
    assert_eq!(
        field_value(&fields, "kinds.field.desired").as_deref(),
        Some("4")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.available").as_deref(),
        Some("3")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.max_surge").as_deref(),
        Some("1")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.max_unavailable").as_deref(),
        Some("25%")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.selector").as_deref(),
        Some("app=web")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.images").as_deref(),
        Some("nginx:1.27")
    );

    let job = json!({
        "metadata": {"name": "report-29384710", "namespace": "batch"},
        "spec": {"completions": 3, "parallelism": 1},
        "status": {
            "succeeded": 3,
            "startTime": "2026-11-15T08:00:00Z",
            "completionTime": "2026-11-15T08:03:04Z"
        }
    });
    let fields = WorkloadKinds.summary_fields(&kind("jobs"), &job);
    assert_eq!(
        field_value(&fields, "kinds.field.completions").as_deref(),
        Some("3/3")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.failed").as_deref(),
        Some("0")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.duration").as_deref(),
        Some("3m4s")
    );
    assert_eq!(
        field_value(&fields, "kinds.field.started_at").as_deref(),
        Some("2026-11-15 08:00:00 UTC")
    );
}

#[test]
fn the_duration_of_a_job_leaves_a_zero_out_as_kubectl_does() {
    for (completed, expected) in [
        ("2026-11-15T08:05:00Z", "5m"),
        ("2026-11-15T11:00:00Z", "3h"),
        ("2026-11-18T08:00:00Z", "3d"),
        ("2026-11-15T13:12:00Z", "5h12m"),
    ] {
        let job = json!({"status": {"startTime": "2026-11-15T08:00:00Z",
            "completionTime": completed}});
        let fields = WorkloadKinds.summary_fields(&kind("jobs"), &job);
        assert_eq!(
            field_value(&fields, "kinds.field.duration").as_deref(),
            Some(expected)
        );
    }
}

/// The ports of the containers of the template of a Deployment or a StatefulSet, each
/// with its container; a DaemonSet (which a forward cannot target) gives none.
#[test]
fn deployment_and_stateful_set_template_ports_name_their_container() {
    let template = json!({"spec": {"containers": [
        {"name": "web", "ports": [
            {"name": "http", "containerPort": 8080},
            {"name": "syslog", "containerPort": 514, "protocol": "UDP"}
        ]},
        {"name": "metrics", "ports": [{"containerPort": 9090, "protocol": "TCP"}]},
        {"name": "no-ports"}
    ]}});
    let object = json!({
        "metadata": {"name": "web", "namespace": "shop"},
        "spec": {"template": template}
    });
    for plural in ["deployments", "statefulsets"] {
        let ports = WorkloadKinds.ports(&kind(plural), &object);
        let read: Vec<String> = ports
            .iter()
            .map(|port| {
                format!(
                    "{} {} {}/{} {}",
                    port.container.as_deref().unwrap_or("-"),
                    port.name.as_deref().unwrap_or("-"),
                    port.port,
                    port.protocol,
                    if port.forwardable() { "forward" } else { "-" }
                )
            })
            .collect();
        assert_eq!(
            read,
            vec![
                "web http 8080/TCP forward",
                "web syslog 514/UDP -",
                "metrics - 9090/TCP forward",
            ],
            "{plural}"
        );
    }
    assert!(WorkloadKinds.ports(&kind("daemonsets"), &object).is_empty());
}

fn pod(name: &str, owner_kind: &str, owner: &str, uid_number: u32) -> serde_json::Value {
    json!({
        "meta": {
            "name": name,
            "namespace": "shop",
            "owner_references": [{
                "kind": owner_kind,
                "name": owner,
                "uid": format!("00000000-0000-4000-8000-{uid_number:012}"),
                "controller": true
            }]
        },
        "node_name": "node-1"
    })
}

#[test]
fn the_claims_of_a_stateful_set_follow_its_first_ordinal() {
    let state = StateFixture::default().into_state();
    let kinds = KindList {
        kinds: builtin_kinds(),
        ..KindList::default()
    };
    let context = RelationContext {
        state: &state,
        pods: &PodIndex::from_state(&state),
        kinds: &kinds,
        rows: &[],
    };
    let claims = |ordinals: serde_json::Value, replicas: i64| -> Vec<String> {
        let set = json!({
            "metadata": {"name": "web", "namespace": "shop"},
            "spec": {"replicas": replicas, "ordinals": ordinals,
                "volumeClaimTemplates": [{"metadata": {"name": "data"}}]},
        });
        WorkloadKinds
            .relations(&kind("statefulsets"), &set, &context)
            .into_iter()
            .filter(|related| related.kind_name == "PersistentVolumeClaim")
            .map(|related| related.name)
            .collect()
    };
    assert_eq!(
        claims(json!({"start": 5}), 3),
        ["data-web-5", "data-web-6", "data-web-7"]
    );
    assert_eq!(claims(json!(null), 2), ["data-web-0", "data-web-1"]);
    assert_eq!(claims(json!({"start": 5}), 0), Vec::<String>::new());
    assert_eq!(claims(json!({"start": i64::MAX}), 3), Vec::<String>::new());
    assert_eq!(claims(json!({"start": 5}), 1_000).len(), 50);
}

#[test]
fn a_deployment_finds_its_replica_sets_and_pods_and_template_references() {
    let fixture: StateFixture = serde_json::from_value(json!({
        "pods": [
            pod("web-5c8d7f9b4c-abcde", "ReplicaSet", "web-5c8d7f9b4c", 1),
            pod("web-5c8d7f9b4c-fghij", "ReplicaSet", "web-5c8d7f9b4c", 1),
            pod("web-api-7d9f8c6b5-klmno", "ReplicaSet", "web-api-7d9f8c6b5", 2),
            pod("report-29384710-pqrst", "Job", "report-29384710", 3),
        ]
    }))
    .unwrap_or_else(|error| panic!("fixture: {error}"));
    let state = fixture.into_state();
    let pods = PodIndex::from_state(&state);
    let kinds = KindList {
        kinds: builtin_kinds(),
        discovered_at: None,
        failure: None,
        namespaces: None,
    };
    let context = RelationContext {
        state: &state,
        pods: &pods,
        kinds: &kinds,
        rows: &[],
    };
    let deployment = json!({
        "metadata": {"name": "web", "namespace": "shop", "uid": "00000000-0000-4000-8000-000000000009"},
        "spec": {"template": {"spec": {
            "serviceAccountName": "web",
            "volumes": [{"name": "conf", "configMap": {"name": "web-conf"}}],
            "containers": [{
                "name": "web",
                "env": [
                    {"name": "PLAIN", "value": "do-not-show"},
                    {"name": "TOKEN", "valueFrom": {"secretKeyRef": {"name": "web-token", "key": "token"}}}
                ]
            }]
        }}}
    });
    let related = WorkloadKinds.relations(&kind("deployments"), &deployment, &context);
    let names: Vec<(&str, &str)> = related
        .iter()
        .map(|item| (item.kind_name.as_str(), item.name.as_str()))
        .collect();
    assert!(
        names.contains(&("ReplicaSet", "web-5c8d7f9b4c")),
        "{names:?}"
    );
    assert!(
        names.contains(&("Pod", "web-5c8d7f9b4c-abcde")),
        "{names:?}"
    );
    assert!(
        names.contains(&("Pod", "web-5c8d7f9b4c-fghij")),
        "{names:?}"
    );
    assert!(
        !names.iter().any(|(_, name)| name.starts_with("web-api")),
        "{names:?}"
    );
    assert!(names.contains(&("ServiceAccount", "web")), "{names:?}");
    assert!(names.contains(&("ConfigMap", "web-conf")), "{names:?}");
    assert!(names.contains(&("Secret", "web-token")), "{names:?}");
    assert!(!format!("{related:?}").contains("do-not-show"));
    let replica_set = related
        .iter()
        .find(|item| item.kind_name == "ReplicaSet")
        .unwrap_or_else(|| panic!("a ReplicaSet"));
    assert_eq!(replica_set.relation, RelationKind::Child);
    assert!(replica_set.key.is_some());

    let cron_job = json!({
        "metadata": {"name": "report", "namespace": "shop", "uid": "00000000-0000-4000-8000-000000000010"},
        "spec": {"schedule": "0 3 * * *"},
        "status": {"active": [{"kind": "Job", "name": "report-29384710", "namespace": "shop"}]}
    });
    let related = WorkloadKinds.relations(&kind("cronjobs"), &cron_job, &context);
    let names: Vec<(&str, &str)> = related
        .iter()
        .map(|item| (item.kind_name.as_str(), item.name.as_str()))
        .collect();
    assert_eq!(
        names.iter().filter(|(kind, _)| *kind == "Job").count(),
        1,
        "{names:?}"
    );
    assert!(
        names.contains(&("Pod", "report-29384710-pqrst")),
        "{names:?}"
    );
}
