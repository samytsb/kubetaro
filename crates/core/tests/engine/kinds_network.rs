//! The hooks of the "Réseau" group: severity from the Table cells, summary fields and
//! relations of Services, EndpointSlices, Ingresses and NetworkPolicies.

use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindList, RelatedObject, ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_core::kinds::{KindEnricher, NetworkKinds, RelationContext, RowCells, builtin_kinds};
use kd_core::model::{Condition, ConditionStatus, Meta, Pairs, Pod, PodIndex, State, Sym};
use serde_json::{Value, json};

fn kind(plural: &str) -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(|kind| kind.plural == plural)
        .unwrap_or_else(|| panic!("no kind {plural}"))
}

fn kinds() -> KindList {
    KindList {
        kinds: builtin_kinds(),
        discovered_at: None,
        failure: None,
        namespaces: None,
    }
}

fn pod(namespace: &str, name: &str, labels: &[(&str, &str)], ready: bool) -> Pod {
    Pod {
        meta: Meta {
            name: Sym::from(name),
            namespace: Some(Sym::from(namespace)),
            labels: Pairs(
                labels
                    .iter()
                    .map(|(key, value)| (Sym::from(*key), Sym::from(*value)))
                    .collect(),
            ),
            ..Meta::default()
        },
        conditions: vec![Condition {
            condition_type: Sym::from("Ready"),
            status: if ready {
                ConditionStatus::True
            } else {
                ConditionStatus::False
            },
            ..Condition::default()
        }],
        ..Pod::default()
    }
}

fn state() -> State {
    let mut state = State::new();
    state.upsert_pod(pod("shop", "web-1", &[("app", "web")], true));
    state.upsert_pod(pod("shop", "web-2", &[("app", "web")], false));
    state.upsert_pod(pod("shop", "api-1", &[("app", "api")], true));
    state.upsert_pod(pod("other", "web-9", &[("app", "web")], true));
    state
}

fn columns(names: &[&str]) -> Vec<ColumnDef> {
    names
        .iter()
        .map(|name| ColumnDef {
            name: (*name).to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        })
        .collect()
}

fn severity(plural: &str, names: &[&str], cells: &[&str]) -> Severity {
    let columns = columns(names);
    let cells: Vec<CellValue> = cells
        .iter()
        .map(|cell| {
            if cell.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text((*cell).to_string())
            }
        })
        .collect();
    NetworkKinds.severity(
        &kind(plural),
        RowCells {
            columns: &columns,
            cells: &cells,
            now: None,
        },
    )
}

fn relations(
    plural: &str,
    object: &Value,
    state: &State,
    rows: &[GenericRow],
) -> Vec<RelatedObject> {
    let index = PodIndex::from_state(state);
    let kinds = kinds();
    let context = RelationContext {
        state,
        pods: &index,
        kinds: &kinds,
        rows,
    };
    NetworkKinds.relations(&kind(plural), object, &context)
}

fn labelled(relations: &[RelatedObject]) -> Vec<(String, String, String)> {
    relations
        .iter()
        .map(|related| {
            (
                related.label.clone().unwrap_or_default(),
                related.kind_name.clone(),
                related.name.clone(),
            )
        })
        .collect()
}

fn fields(plural: &str, object: &Value) -> Vec<(String, String)> {
    NetworkKinds
        .summary_fields(&kind(plural), object)
        .into_iter()
        .map(|field| (field.label, field.value))
        .collect()
}

fn has(fields: &[(String, String)], label: &str, value: &str) -> bool {
    fields
        .iter()
        .any(|(found_label, found)| found_label == label && found == value)
}

#[test]
fn severity_reads_the_table_cells() {
    let service = ["Name", "Type", "Cluster-IP", "External-IP", "Port(s)"];
    assert_eq!(
        severity(
            "services",
            &service,
            &["web", "ClusterIP", "10.0.0.1", "<none>", "80/TCP"]
        ),
        Severity::Healthy
    );
    assert_eq!(
        severity(
            "services",
            &service,
            &["web", "LoadBalancer", "10.0.0.1", "<pending>", "80/TCP"]
        ),
        Severity::Warning
    );
    assert_eq!(
        severity(
            "services",
            &service,
            &["web", "LoadBalancer", "10.0.0.1", "34.1.2.3", "80/TCP"]
        ),
        Severity::Healthy
    );
    let slice = ["Name", "AddressType", "Ports", "Endpoints"];
    assert_eq!(
        severity(
            "endpointslices",
            &slice,
            &["web-x", "IPv4", "8080", "<unset>"]
        ),
        Severity::Warning
    );
    assert_eq!(
        severity(
            "endpointslices",
            &slice,
            &["web-x", "IPv4", "8080", "10.1.0.4"]
        ),
        Severity::Healthy
    );
    let ingress = ["Name", "Class", "Hosts", "Address", "Ports"];
    assert_eq!(
        severity(
            "ingresses",
            &ingress,
            &["public", "nginx", "shop.example.com", "", "80"]
        ),
        Severity::Warning
    );
    assert_eq!(
        severity("ingresses", &["Name"], &["public"]),
        Severity::Unknown
    );
}

#[test]
fn a_service_shows_its_ports_and_selected_pods() {
    let service = json!({
        "metadata": {"name": "web", "namespace": "shop", "uid": "svc-uid"},
        "spec": {
            "type": "LoadBalancer",
            "clusterIP": "10.96.0.10",
            "selector": {"app": "web"},
            "ports": [{"name": "http", "port": 80, "targetPort": 8080, "protocol": "TCP", "nodePort": 30080}]
        },
        "status": {"loadBalancer": {}}
    });
    let fields = fields("services", &service);
    assert!(has(&fields, "kinds.field.service_type", "LoadBalancer"));
    assert!(has(&fields, "kinds.field.cluster_ip", "10.96.0.10"));
    assert!(has(&fields, "kinds.field.load_balancer", "<pending>"));
    assert!(has(
        &fields,
        "kinds.field.service_port",
        "http 80→8080/TCP nodePort 30080"
    ));
    assert!(has(&fields, "kinds.field.service_selector", "app=web"));

    let slice_kind = kind("endpointslices").kind;
    let row = GenericRow {
        key: ObjectKey::namespaced(slice_kind, "shop", "web-abcde"),
        uid: Some("slice-uid".to_string()),
        resource_version: None,
        cells: Vec::new(),
        primary_cells: 0,
        created_at: None,
        deleting_at: None,
        severity: Severity::Healthy,
        marks: Default::default(),
        labels: vec![("kubernetes.io/service-name".to_string(), "web".to_string())],
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    };
    let found = labelled(&relations("services", &service, &state(), &[row]));
    assert_eq!(
        found,
        vec![
            (
                "kinds.relation.selected_pod_ready".into(),
                "Pod".into(),
                "web-1".into()
            ),
            (
                "kinds.relation.selected_pod_not_ready".into(),
                "Pod".into(),
                "web-2".into()
            ),
            (
                "kinds.relation.endpoint_slice".into(),
                "EndpointSlice".into(),
                "web-abcde".into()
            ),
        ]
    );

    let headless = json!({"metadata": {"name": "ext", "namespace": "shop"}, "spec": {"type": "ExternalName", "externalName": "db.example.com"}});
    assert!(relations("services", &headless, &state(), &[]).is_empty());
}

/// Each port of a Service is one `PortView` for the "Ports" section: named or not, a
/// numeric or a named targetPort, its nodePort; UDP is listed but cannot be forwarded,
/// and an entry without a valid port is left out.
#[test]
fn a_service_gives_its_ports_one_by_one() {
    let service = json!({
        "metadata": {"name": "web", "namespace": "shop"},
        "spec": {
            "type": "NodePort",
            "ports": [
                {"name": "http", "port": 80, "targetPort": 8080, "protocol": "TCP", "nodePort": 30080},
                {"name": "grpc", "port": 9000, "targetPort": "grpc"},
                {"name": "dns", "port": 53, "protocol": "UDP"},
                {"name": "broken", "port": 0}
            ]
        }
    });
    let ports = NetworkKinds.ports(&kind("services"), &service);
    let read: Vec<String> = ports
        .iter()
        .map(|port| {
            format!(
                "{} {}→{}/{} nodePort {}",
                port.name.as_deref().unwrap_or("-"),
                port.port,
                port.target_port.as_deref().unwrap_or("-"),
                port.protocol,
                port.node_port
                    .map_or_else(|| "-".to_string(), |node| node.to_string())
            )
        })
        .collect();
    assert_eq!(
        read,
        vec![
            "http 80→8080/TCP nodePort 30080",
            "grpc 9000→grpc/TCP nodePort -",
            "dns 53→-/UDP nodePort -",
        ]
    );
    let forwardable: Vec<bool> = ports.iter().map(|port| port.forwardable()).collect();
    assert_eq!(forwardable, vec![true, true, false]);
    assert!(ports.iter().all(|port| port.container.is_none()));
    // The other kinds of the group declare no port.
    assert!(NetworkKinds.ports(&kind("ingresses"), &service).is_empty());
}

#[test]
fn an_endpoint_slice_counts_ready_endpoints_and_finds_its_service() {
    let slice = json!({
        "metadata": {"name": "web-abcde", "namespace": "shop", "labels": {"kubernetes.io/service-name": "web"}},
        "addressType": "IPv4",
        "endpoints": [
            {"addresses": ["10.1.0.1"], "conditions": {"ready": true}, "targetRef": {"kind": "Pod", "name": "web-1", "namespace": "shop"}},
            {"addresses": ["10.1.0.2"], "conditions": {"ready": false}, "targetRef": {"kind": "Pod", "name": "web-2", "namespace": "shop"}},
            {"addresses": ["10.1.0.3"], "conditions": {}}
        ],
        "ports": [{"name": "http", "port": 8080, "protocol": "TCP"}]
    });
    let fields = fields("endpointslices", &slice);
    assert!(has(&fields, "kinds.field.endpoints_ready", "2"));
    assert!(has(&fields, "kinds.field.endpoints_not_ready", "1"));
    assert!(has(&fields, "kinds.field.endpoint_port", "http 8080/TCP"));
    let found = relations("endpointslices", &slice, &state(), &[]);
    assert_eq!(found[0].kind_name, "Service");
    assert!(found[0].key.is_some());
    assert_eq!(
        labelled(&found[1..]),
        vec![
            (
                "kinds.relation.endpoint_ready".into(),
                "Pod".into(),
                "web-1".into()
            ),
            (
                "kinds.relation.endpoint_not_ready".into(),
                "Pod".into(),
                "web-2".into()
            ),
        ]
    );
    assert_eq!(found[1].key.as_ref().map(|key| key.kind), Some(Kind::Pod));
}

#[test]
fn an_ingress_lists_its_rules_backends_and_tls_secret_names() {
    let ingress = json!({
        "metadata": {"name": "public", "namespace": "shop"},
        "spec": {
            "ingressClassName": "nginx",
            "tls": [{"hosts": ["shop.example.com"], "secretName": "shop-tls"}],
            "rules": [{"host": "shop.example.com", "http": {"paths": [
                {"path": "/", "pathType": "Prefix", "backend": {"service": {"name": "web", "port": {"number": 80}}}},
                {"path": "/api", "pathType": "Prefix", "backend": {"service": {"name": "api", "port": {"name": "http"}}}},
                {"path": "/v2", "pathType": "Prefix", "backend": {"service": {"name": "api", "port": {"number": 81}}}}
            ]}}]
        },
        "status": {"loadBalancer": {"ingress": [{"ip": "34.1.2.3"}]}}
    });
    let fields = fields("ingresses", &ingress);
    assert!(has(&fields, "kinds.field.ingress_class", "nginx"));
    assert!(has(
        &fields,
        "kinds.field.ingress_rule",
        "shop.example.com/ → web:80"
    ));
    assert!(has(
        &fields,
        "kinds.field.ingress_rule",
        "shop.example.com/api → api:http"
    ));
    assert!(has(
        &fields,
        "kinds.field.ingress_tls",
        "shop.example.com → shop-tls"
    ));
    assert!(has(&fields, "kinds.field.ingress_address", "34.1.2.3"));
    let found = relations("ingresses", &ingress, &state(), &[]);
    assert_eq!(
        labelled(&found),
        vec![
            (
                "kinds.relation.ingress_backend".into(),
                "Service".into(),
                "web".into()
            ),
            (
                "kinds.relation.ingress_backend".into(),
                "Service".into(),
                "api".into()
            ),
            (
                "kinds.relation.tls_secret".into(),
                "Secret".into(),
                "shop-tls".into()
            ),
            (
                "kinds.relation.ingress_class".into(),
                "IngressClass".into(),
                "nginx".into()
            ),
        ]
    );
    let secret = &found[2];
    assert_eq!(secret.key.as_ref().map(|key| key.kind), Some(Kind::Secret));
    assert_eq!(found[3].namespace, None);
}

#[test]
fn a_network_policy_counts_rules_and_selects_pods() {
    let deny_all = json!({
        "metadata": {"name": "default-deny", "namespace": "shop"},
        "spec": {"podSelector": {}, "policyTypes": ["Ingress"]}
    });
    let fields_deny = fields("networkpolicies", &deny_all);
    assert!(has(&fields_deny, "kinds.field.policy_pod_selector", "{}"));
    assert!(has(&fields_deny, "kinds.field.policy_ingress_rules", "0"));
    assert_eq!(
        relations("networkpolicies", &deny_all, &state(), &[]).len(),
        3
    );

    let allow = json!({
        "metadata": {"name": "allow-web", "namespace": "shop"},
        "spec": {
            "podSelector": {"matchExpressions": [{"key": "app", "operator": "In", "values": ["web"]}]},
            "ingress": [{"from": [{"podSelector": {"matchLabels": {"app": "gateway"}}}]}],
            "egress": [{}, {}]
        }
    });
    let fields_allow = fields("networkpolicies", &allow);
    assert!(has(
        &fields_allow,
        "kinds.field.policy_types",
        "Ingress, Egress"
    ));
    assert!(has(&fields_allow, "kinds.field.policy_ingress_rules", "1"));
    assert!(has(&fields_allow, "kinds.field.policy_egress_rules", "2"));
    let names: Vec<String> = relations("networkpolicies", &allow, &state(), &[])
        .into_iter()
        .map(|related| related.name)
        .collect();
    assert_eq!(names, vec!["web-1".to_string(), "web-2".to_string()]);
}
