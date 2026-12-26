//! The hooks of the "Contrôle d'accès" group: binding severity, rules and subjects in
//! the summary, and the relations of ServiceAccounts, roles and bindings.

use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindList, RelatedObject, ResourceId, ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_core::kinds::{RelationContext, RowCells, builtin_kinds, enricher_for};
use kd_core::model::{PodIndex, StateFixture};
use serde_json::{Value, json};

const RBAC: &str = "rbac.authorization.k8s.io";

fn kinds() -> KindList {
    KindList {
        kinds: builtin_kinds(),
        discovered_at: None,
        failure: None,
        namespaces: None,
    }
}

fn kind_of(plural: &str) -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(|kind| kind.plural == plural)
        .expect("a builtin kind")
}

fn column(name: &str) -> ColumnDef {
    ColumnDef {
        name: name.to_string(),
        column_type: ColumnType::String,
        format: String::new(),
        priority: 0,
    }
}

fn binding_severity(role: &str, users: &str, groups: &str, accounts: &str) -> Severity {
    let columns: Vec<ColumnDef> = ["Name", "Role", "Users", "Groups", "ServiceAccounts"]
        .into_iter()
        .map(column)
        .collect();
    let cells: Vec<CellValue> = ["b", role, users, groups, accounts]
        .into_iter()
        .map(|text| CellValue::Text(text.to_string()))
        .collect();
    let kind = kind_of("clusterrolebindings");
    enricher_for(&kind).severity(
        &kind,
        RowCells {
            columns: &columns,
            cells: &cells,
            now: None,
        },
    )
}

#[test]
fn bindings_get_a_severity_from_their_cells() {
    assert_eq!(
        binding_severity("ClusterRole/view", "", "system:unauthenticated", ""),
        Severity::Failing
    );
    assert_eq!(
        binding_severity(
            "ClusterRole/system:discovery",
            "",
            "system:authenticated",
            ""
        ),
        Severity::Healthy
    );
    assert_eq!(
        binding_severity("ClusterRole/cluster-admin", "alice", "", ""),
        Severity::Warning
    );
    assert_eq!(
        binding_severity("ClusterRole/cluster-admin", "", "system:masters", ""),
        Severity::Healthy
    );
    assert_eq!(
        binding_severity("ClusterRole/view", "", "", ""),
        Severity::Warning
    );
    assert_eq!(
        binding_severity("Role/pod-reader", "", "", "shop/web"),
        Severity::Healthy
    );
}

fn field_values(kind: &ResourceKind, object: &Value, label: &str) -> Vec<String> {
    enricher_for(kind)
        .summary_fields(kind, object)
        .into_iter()
        .filter(|field| field.label == label)
        .map(|field| field.value)
        .collect()
}

#[test]
fn roles_list_their_rules_and_aggregation() {
    let role = json!({
        "metadata": {"name": "custom", "labels": {
            "rbac.authorization.k8s.io/aggregate-to-view": "true"
        }},
        "aggregationRule": {"clusterRoleSelectors": [
            {"matchLabels": {"team": "shop"}}
        ]},
        "rules": [
            {"apiGroups": [""], "resources": ["pods", "pods/log"], "verbs": ["get", "list"]},
            {"apiGroups": ["apps"], "resources": ["deployments"], "resourceNames": ["web"], "verbs": ["patch"]},
            {"nonResourceURLs": ["/healthz"], "verbs": ["get"]}
        ]
    });
    let kind = kind_of("clusterroles");
    assert_eq!(
        field_values(&kind, &role, "kinds.field.rbac_rule"),
        vec![
            "\"\" | pods, pods/log | get, list",
            "apps | deployments [web] | patch",
            " | /healthz | get",
        ]
    );
    assert_eq!(
        field_values(&kind, &role, "kinds.field.rbac_rule_count"),
        vec!["3"]
    );
    assert_eq!(
        field_values(&kind, &role, "kinds.field.rbac_aggregation"),
        vec!["team=shop"]
    );
    assert_eq!(
        field_values(&kind, &role, "kinds.field.rbac_aggregates_to"),
        vec!["view"]
    );
}

fn generic_row(plural: &str, namespace: Option<&str>, name: &str, cells: &[&str]) -> GenericRow {
    GenericRow {
        key: ObjectKey {
            kind: Kind::Resource(ResourceId::of(RBAC, plural)),
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
        },
        uid: None,
        resource_version: None,
        cells: cells
            .iter()
            .map(|text| CellValue::Text((*text).to_string()))
            .collect(),
        primary_cells: 2,
        created_at: None,
        deleting_at: None,
        severity: Severity::Healthy,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    }
}

fn labels(relations: &[RelatedObject]) -> Vec<(String, String, bool)> {
    relations
        .iter()
        .map(|related| {
            (
                related.label.clone().unwrap_or_default(),
                format!("{}:{}", related.kind_name, related.name),
                related.key.is_some(),
            )
        })
        .collect()
}

#[test]
fn bindings_link_their_role_subjects_and_pods() {
    let fixture: StateFixture = serde_json::from_value(json!({
        "pods": [
            {"meta": {"name": "web-0", "namespace": "shop"}, "service_account": "web"},
            {"meta": {"name": "api-0", "namespace": "shop"}}
        ]
    }))
    .expect("a fixture");
    let state = fixture.into_state();
    let pods = PodIndex::from_state(&state);
    let kinds = kinds();
    let rows = vec![generic_row(
        "rolebindings",
        Some("shop"),
        "web-reader",
        &["web-reader", "Role/pod-reader", "", "", "shop/web"],
    )];
    let context = RelationContext {
        state: &state,
        pods: &pods,
        kinds: &kinds,
        rows: &rows,
    };

    let binding = json!({
        "metadata": {"name": "web-reader", "namespace": "shop"},
        "roleRef": {"kind": "Role", "name": "pod-reader"},
        "subjects": [
            {"kind": "ServiceAccount", "name": "web"},
            {"kind": "Group", "name": "developers"}
        ]
    });
    let kind = kind_of("rolebindings");
    let relations = enricher_for(&kind).relations(&kind, &binding, &context);
    assert_eq!(
        labels(&relations),
        vec![
            (
                "kinds.relation.rbac_role_ref".into(),
                "Role:pod-reader".into(),
                true
            ),
            (
                "kinds.relation.rbac_subject".into(),
                "ServiceAccount:web".into(),
                true
            ),
            (
                "kinds.relation.rbac_subject".into(),
                "Group:developers".into(),
                false
            ),
            (
                "kinds.relation.rbac_granted_pod".into(),
                "Pod:web-0".into(),
                true
            ),
        ]
    );
    assert_eq!(
        field_values(&kind, &binding, "kinds.field.rbac_subject"),
        vec!["ServiceAccount | shop | web", "Group |  | developers"]
    );

    // The ServiceAccount: its Pod, its pull Secret and the binding row that names it.
    let account = json!({
        "metadata": {"name": "web", "namespace": "shop"},
        "imagePullSecrets": [{"name": "regcred"}]
    });
    let sa = kind_of("serviceaccounts");
    let relations = enricher_for(&sa).relations(&sa, &account, &context);
    assert_eq!(
        labels(&relations),
        vec![
            ("kinds.relation.sa_pod".into(), "Pod:web-0".into(), true),
            (
                "kinds.relation.sa_pull_secret".into(),
                "Secret:regcred".into(),
                true
            ),
            (
                "kinds.relation.rbac_bound_by".into(),
                "RoleBinding:web-reader".into(),
                true
            ),
        ]
    );

    // The Role: the binding row that names it.
    let role = json!({"metadata": {"name": "pod-reader", "namespace": "shop"}});
    let roles = kind_of("roles");
    let relations = enricher_for(&roles).relations(&roles, &role, &context);
    assert_eq!(
        labels(&relations),
        vec![(
            "kinds.relation.rbac_bound_by".into(),
            "RoleBinding:web-reader".into(),
            true
        )]
    );
}
