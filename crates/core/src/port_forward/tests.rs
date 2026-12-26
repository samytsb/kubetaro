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

/// What kubectl writes on stderr, and what the app reads in it.
#[test]
fn the_lines_of_kubectl_say_why() {
    let service = target("prod", "payments", "api", 8080, 80);
    let pod = ForwardTarget {
        kind: ForwardKind::Pod,
        name: "api-0".to_string(),
        ..service.clone()
    };
    let node = |answer: &str| {
        format!(
            "an error occurred forwarding 8080 -> 80: error forwarding port 80 to pod 3a, uid : {answer}"
        )
    };
    let cases = [
        (
            &service,
            "error: lost connection to pod".to_string(),
            Some(Sign::Lost),
        ),
        (
            &service,
            "portforward.go:340] error creating error stream for port 8080 -> 80: Timeout occurred"
                .to_string(),
            Some(Sign::Lost),
        ),
        (
            &service,
            node("network namespace for sandbox \"3a\" is closed"),
            Some(Sign::PodGone),
        ),
        (
            &service,
            node("exit status 1: No such container: 3a"),
            Some(Sign::PodGone),
        ),
        (
            &service,
            node("failed to connect to localhost:80: connect: connection refused"),
            Some(Sign::Refused),
        ),
        // The Pod lives: kubectl decides whether it goes on.
        (&service, node("write: broken pipe"), None),
        (&service, node("socat not found"), None),
        (
            &service,
            "Error from server (NotFound): services \"api\" not found".to_string(),
            Some(Sign::TargetGone),
        ),
        // The Pod it picked went away in between: the Service is still there.
        (
            &service,
            "Error from server (NotFound): pods \"api-7d9\" not found".to_string(),
            Some(Sign::PodGone),
        ),
        (
            &pod,
            "Error from server (NotFound): pods \"api-0\" not found".to_string(),
            Some(Sign::TargetGone),
        ),
        (
            &pod,
            "error: unable to forward port because pod is not running. Current status=Succeeded"
                .to_string(),
            Some(Sign::TargetGone),
        ),
        (
            &pod,
            "error: unable to forward port because pod is not running. Current status=Pending"
                .to_string(),
            Some(Sign::PodNotReady),
        ),
        (
            &service,
            "error: You must be logged in to the server (Unauthorized)".to_string(),
            Some(Sign::SignIn),
        ),
        (
            &service,
            "Unable to connect to the server: getting credentials: exec: executable aws failed \
             with exit code 255"
                .to_string(),
            Some(Sign::SignIn),
        ),
        (
            &service,
            "Error from server (Forbidden): pods \"api-7d9\" is forbidden: User \"jane\" cannot \
             create resource \"pods/portforward\""
                .to_string(),
            Some(Sign::Forbidden),
        ),
        (
            &service,
            "error: error upgrading connection: pods \"api-7d9\" is forbidden: exceeded quota: small"
                .to_string(),
            Some(Sign::Denied),
        ),
        (
            &service,
            "Error from server (Forbidden): admission webhook \"x.example.com\" denied the \
             request: no port-forward in production"
                .to_string(),
            Some(Sign::Denied),
        ),
        (
            &service,
            "error: error upgrading connection: unable to upgrade connection: Forbidden \
             (user=jane, verb=create, resource=nodes, subresource=proxy)"
                .to_string(),
            Some(Sign::Forbidden),
        ),
        (
            &service,
            "Unable to connect to the server: dial tcp: lookup k8s.example: no such host"
                .to_string(),
            Some(Sign::Unreachable),
        ),
        (&service, "Handling connection for 8080".to_string(), None),
    ];
    for (target, line, sign) in cases {
        assert_eq!(Sign::of(&line, target), sign, "{line}");
    }
}

/// The Pods of a namespace: `(name, uid, app label, phase, ready, being deleted)`.
fn pods(pods: &[(&str, u8, &str, &str, bool, bool)]) -> crate::model::State {
    let pods: Vec<Value> = pods
        .iter()
        .map(|(name, uid, app, phase, ready, deleted)| {
            serde_json::json!({
                "meta": {
                    "name": name, "namespace": "payments", "labels": {"app": app},
                    "uid": format!("{uid:08}-0000-0000-0000-000000000000"),
                    "deleted_at": deleted.then_some(1),
                },
                "phase": phase,
                "conditions": [{"condition_type": "Ready", "status": if *ready { "True" } else { "False" }}],
            })
        })
        .collect();
    let fixture: crate::model::StateFixture = serde_json::from_value(serde_json::json!({
        "pods": pods,
        "freshness": [{"kind": "Pod", "freshness": {"state": "live"}}],
    }))
    .expect("fixture");
    fixture.into_state()
}

/// The Pods behind a Service: kubectl picks among the best ones, a rollout replaces them,
/// and a list that is not live says nothing.
#[test]
fn the_pods_behind_a_forward_are_read_from_the_watch() {
    let service = serde_json::json!({"spec": {"selector": {"app": "api"}}});
    let behind = ForwardPods::of(ForwardKind::Service, "payments", "api", &service)
        .expect("a Service with a selector");
    let names = |state: &crate::model::State| -> Vec<String> {
        let picked = behind.pickable(state).expect("live");
        picked.into_keys().map(|key| key.name).collect()
    };

    let before = pods(&[
        ("api-a", 1, "api", "Running", true, false),
        ("api-b", 2, "api", "Pending", false, false),
        ("web-a", 3, "web", "Running", true, false),
    ]);
    assert_eq!(names(&before), ["api-a"]);
    assert_eq!(behind.any_ready(&before), Some(true));
    let seen = behind.pickable(&before).expect("live");

    // The new Pod is not ready yet, the old one still answers, then both change.
    let during = pods(&[
        ("api-a", 1, "api", "Running", false, true),
        ("api-b", 2, "api", "Running", false, false),
    ]);
    assert!(!behind.all_gone(&during, &seen));
    assert_eq!(behind.any_ready(&during), Some(false));
    let after = pods(&[("api-b", 2, "api", "Running", true, false)]);
    assert!(behind.all_gone(&after, &seen));
    assert_eq!(behind.any_ready(&after), Some(true));

    // The same name with another uid is another Pod; an ended one is gone.
    let again = pods(&[("api-a", 9, "api", "Running", true, false)]);
    assert!(behind.all_gone(&again, &seen));
    let ended = pods(&[("api-a", 1, "api", "Failed", false, false)]);
    assert!(behind.all_gone(&ended, &seen));

    // No Pod at all: a Service may have moved to other labels, a Deployment has not.
    let none = pods(&[]);
    assert_eq!(behind.any_ready(&none), None);
    let deployment = serde_json::json!({"spec": {"selector": {"matchLabels": {"app": "api"}}}});
    let fixed = ForwardPods::of(ForwardKind::Deployment, "payments", "api", &deployment)
        .expect("a Deployment");
    assert_eq!(fixed.any_ready(&none), Some(false));

    let stale = crate::model::State::new();
    assert_eq!(behind.pickable(&stale), None);
    assert_eq!(behind.any_ready(&stale), None);
    assert!(!behind.all_gone(&stale, &seen), "nothing is known");
    let everything = serde_json::json!({"spec": {}});
    assert_eq!(
        ForwardPods::of(ForwardKind::Service, "payments", "api", &everything),
        None
    );
}
