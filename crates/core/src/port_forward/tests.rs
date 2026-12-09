use super::*;

fn target(context: &str, namespace: &str, name: &str, local: u16, remote: u16) -> ForwardTarget {
    ForwardTarget {
        context: context.to_string(),
        namespace: namespace.to_string(),
        kind: ForwardKind::Service,
        name: name.to_string(),
        local,
        remote,
    }
}

#[test]
fn the_argv_is_a_list_on_127_0_0_1() {
    // A context name with shell syntax is one argument, never a command.
    let args = forward_args(&target("prod $(touch pwned)", "payments", "api", 8080, 80));
    assert_eq!(
        args,
        Ok(vec![
            "--context=prod $(touch pwned)".to_string(),
            "--namespace=payments".to_string(),
            "port-forward".to_string(),
            "--address=127.0.0.1".to_string(),
            "service/api".to_string(),
            "8080:80".to_string(),
        ])
    );
    let refused = [
        target("", "payments", "api", 8080, 80),
        target("--kubeconfig=/tmp/x", "payments", "api", 8080, 80),
        target("prod", "-n", "api", 8080, 80),
        target("prod", "payments", "-api", 8080, 80),
        target("prod", "payments", "a\npi", 8080, 80),
        target("prod", "pay\0ments", "api", 8080, 80),
        target("prod", "payments", "api/../x", 8080, 80),
        target("prod", "payments", "api", 80, 80),
        target("prod", "payments", "api", 8080, 0),
    ];
    for refused in refused {
        assert_eq!(forward_args(&refused), Err(InvalidTarget), "{refused:?}");
    }
}

#[test]
fn declared_ports_are_tcp_once_with_valid_names() {
    let service = serde_json::json!({"spec": {"ports": [
        {"name": "http", "port": 80, "protocol": "TCP"},
        {"name": "dns", "port": 53, "protocol": "UDP"},
        {"name": "Not_Valid", "port": 443},
        {"name": "again", "port": 80},
    ]}});
    assert_eq!(
        declared_ports(ForwardKind::Service, &service),
        vec![(80, Some("http".to_string())), (443, None)]
    );
    let deployment = serde_json::json!({"spec": {"template": {"spec": {"containers": [
        {"name": "web", "ports": [{"containerPort": 8080, "name": "web"}]},
        {"name": "sidecar", "ports": [{"containerPort": 9090}, {"containerPort": 70000}]},
    ]}}}});
    assert_eq!(
        declared_ports(ForwardKind::Deployment, &deployment),
        vec![(8080, Some("web".to_string())), (9090, None)]
    );
    assert!(declared_ports(ForwardKind::Pod, &deployment).is_empty());
}
