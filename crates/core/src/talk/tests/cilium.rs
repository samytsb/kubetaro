//! The table of cases of the policies of Cilium: what they say as a NetworkPolicy does, and
//! what they say otherwise.

use kd_api::talk::{cilium_cluster_policies, cilium_policies};

use super::*;

const OWN: &str = "io.kubernetes.pod.namespace";

fn kind(plural: &str, name: &str, namespaced: bool) -> ResourceKind {
    ResourceKind {
        version: "v2".to_string(),
        ..served("cilium.io", plural, name, namespaced)
    }
}

fn own_path(namespace: &str) -> String {
    format!("/apis/cilium.io/v2/namespaces/{namespace}/ciliumnetworkpolicies")
}

const CLUSTER_PATH: &str = "/apis/cilium.io/v2/ciliumclusterwidenetworkpolicies";

/// A cluster with the policies `own` of Cilium, those of the cluster being the ones without a
/// namespace.
fn cluster(pods: Vec<Built>, policies: Vec<Value>, own: Vec<Value>) -> Cluster {
    let mut cluster = Cluster::new(pods, policies);
    cluster.labels = vec![
        ("shop", json!({"team": "web"})),
        ("payments", json!({"team": "money"})),
    ];
    cluster.kinds.kinds = vec![
        kind("ciliumnetworkpolicies", "CiliumNetworkPolicy", true),
        kind(
            "ciliumclusterwidenetworkpolicies",
            "CiliumClusterwideNetworkPolicy",
            false,
        ),
    ];
    let of = |namespace: Option<&str>| -> Value {
        let own = own.iter().filter(|policy| {
            policy["metadata"].get("namespace").and_then(Value::as_str) == namespace
        });
        json!({"metadata": {}, "items": own.collect::<Vec<_>>()})
    };
    cluster.objects = vec![(CLUSTER_PATH.to_string(), of(None))];
    for namespace in ["shop", "payments"] {
        let path = own_path(namespace);
        cluster.objects.push((path, of(Some(namespace))));
    }
    cluster
}

/// A CiliumNetworkPolicy of `payments` for all its Pods.
fn ours(spec: Value) -> Value {
    let mut spec = spec;
    if spec.get("endpointSelector").is_none() {
        spec["endpointSelector"] = json!({});
    }
    policy("payments", "c", spec)
}

/// A CiliumNetworkPolicy of `shop` for all its Pods, with one `egress` rule.
fn out(rule: Value) -> Value {
    policy(
        "shop",
        "c",
        json!({"endpointSelector": {}, "egress": [rule]}),
    )
}

fn clusterwide(spec: Value) -> Value {
    json!({"metadata": {"name": "w"}, "spec": spec})
}

fn usual_pods() -> Vec<Built> {
    let account = json!("storefront-account");
    vec![storefront().set("/spec/serviceAccountName", account), api()]
}

async fn case(own: Value, port: Option<&str>) -> TalkBetween {
    cluster(usual_pods(), Vec::new(), vec![own])
        .usual(port)
        .await
}

/// The end `storefront` through one `ingress` rule of `payments`.
async fn comes_in(rule: Value, port: Option<&str>) -> TalkBetween {
    case(ours(json!({"ingress": [rule]})), port).await
}

fn from_labels(labels: Value) -> Value {
    json!({"fromEndpoints": [{"matchLabels": labels}]})
}

#[tokio::test(start_paused = true)]
async fn whom_a_rule_is_about() {
    let term = |key: &str, operator: &str, values: &[&str]| {
        let term = json!({"key": key, "operator": operator, "values": values});
        json!({"fromEndpoints": [{"matchExpressions": [term]}]})
    };
    for (why, rule, expected) in [
        ("an empty rule: nobody, not everybody", json!({}), Nothing),
        (
            "an empty selector: the Pods of the namespace of the policy",
            json!({"fromEndpoints": [{}]}),
            Nothing,
        ),
        (
            "labels alone: in that namespace too",
            from_labels(json!({"app": "storefront"})),
            Nothing,
        ),
        (
            "the namespace among the labels",
            from_labels(json!({"app": "storefront", "k8s:io.kubernetes.pod.namespace": "shop"})),
            All,
        ),
        (
            "without a source",
            from_labels(json!({"any:app": "storefront", OWN: "shop"})),
            All,
        ),
        (
            "another namespace",
            from_labels(json!({OWN: "payments"})),
            Nothing,
        ),
        (
            "a label of another source than Kubernetes",
            from_labels(json!({"container:app": "storefront", OWN: "shop"})),
            Nothing,
        ),
        (
            "a label of the namespace",
            from_labels(json!({"k8s:io.cilium.k8s.namespace.labels.team": "web"})),
            All,
        ),
        (
            "one it does not have",
            from_labels(json!({"io.cilium.k8s.namespace.labels.team": "money"})),
            Nothing,
        ),
        (
            "one of some namespaces",
            term(OWN, "In", &["shop", "x"]),
            All,
        ),
        ("any namespace", term(OWN, "Exists", &[]), All),
        ("but this one", term(OWN, "NotIn", &["shop"]), Nothing),
        (
            "a ServiceAccount",
            from_labels(json!({
                "io.cilium.k8s.policy.serviceaccount": "storefront-account", OWN: "shop",
            })),
            All,
        ),
        (
            "the name of the cluster, which the app does not know",
            from_labels(json!({"io.cilium.k8s.policy.cluster": "blue", OWN: "shop"})),
            Unknown,
        ),
        (
            "one of two",
            json!({"fromEndpoints": [{}, {"matchLabels": {OWN: "shop"}}]}),
            All,
        ),
        ("an empty list", json!({"fromEndpoints": []}), Nothing),
        (
            "an empty list with ports",
            json!({"fromEndpoints": [], "toPorts": [{"ports": [{"port": "8080"}]}]}),
            Unknown,
        ),
        ("everything", json!({"fromEntities": ["all"]}), All),
        ("the cluster", json!({"fromEntities": ["cluster"]}), All),
        ("outside", json!({"fromEntities": ["world"]}), Nothing),
        (
            "one of two",
            json!({"fromEntities": ["world", "cluster"]}),
            All,
        ),
        (
            "the Node",
            json!({"fromEntities": ["host", "remote-node"]}),
            Nothing,
        ),
        (
            "the API server",
            json!({"fromEntities": ["kube-apiserver"]}),
            Nothing,
        ),
        (
            "one this code does not know",
            json!({"fromEntities": ["moon"]}),
            Unknown,
        ),
        (
            "a reserved label",
            from_labels(json!({"reserved:host": ""})),
            Nothing,
        ),
        (
            "Nodes by their labels",
            json!({"fromNodes": [{"matchLabels": {}}]}),
            Nothing,
        ),
        (
            "a range that holds the Pod",
            json!({"fromCIDR": ["10.0.0.0/8"]}),
            Nothing,
        ),
        (
            "the same",
            json!({"fromCIDRSet": [{"cidr": "10.0.0.0/8"}]}),
            Nothing,
        ),
        (
            "a group of ranges",
            json!({"fromCIDRSet": [{"cidrGroupRef": "vpn"}]}),
            Nothing,
        ),
        (
            "two kinds of peers, which Cilium refuses",
            json!({"fromEndpoints": [{}], "fromEntities": ["cluster"]}),
            Unknown,
        ),
        (
            "a limit of old versions",
            json!({"fromEntities": ["cluster"], "fromRequires": [{"matchLabels": {}}]}),
            Unknown,
        ),
    ] {
        let answer = comes_in(rule.clone(), None).await;
        assert_eq!(answer.passes, expected, "{why}: {rule}");
    }
}

#[tokio::test(start_paused = true)]
async fn on_which_ports() {
    let to = |ports: Value| json!({"fromEntities": ["cluster"], "toPorts": [{"ports": ports}]});
    let http = json!({"http": [{"method": "GET"}]});
    for (why, rule, port, expected, texts) in [
        (
            "a number",
            to(json!([{"port": "8080", "protocol": "TCP"}])),
            "8080/TCP",
            All,
            vec!["8080/TCP"],
        ),
        (
            "another one",
            to(json!([{"port": "8080", "protocol": "TCP"}])),
            "9090/TCP",
            Nothing,
            vec!["8080/TCP"],
        ),
        (
            "without a protocol: the three",
            to(json!([{"port": "8080"}])),
            "8080/SCTP",
            All,
            vec!["8080/ANY"],
        ),
        (
            "ANY",
            to(json!([{"port": "8080", "protocol": "ANY"}])),
            "8080/UDP",
            All,
            vec!["8080/ANY"],
        ),
        (
            "a name",
            to(json!([{"port": "http", "protocol": "TCP"}])),
            "8080/TCP",
            All,
            vec!["http/TCP"],
        ),
        (
            "a name nothing has",
            to(json!([{"port": "web"}])),
            "8080/TCP",
            Nothing,
            vec!["web/ANY"],
        ),
        (
            "port 0: them all",
            to(json!([{"port": "0", "protocol": "TCP"}])),
            "1/TCP",
            All,
            vec!["TCP"],
        ),
        (
            "a range",
            to(json!([{"port": "8000", "endPort": 8100, "protocol": "TCP"}])),
            "8080/TCP",
            All,
            vec!["8000-8100/TCP"],
        ),
        (
            "ports alone: from everybody",
            json!({"toPorts": [{"ports": [{"port": "8080", "protocol": "TCP"}]}]}),
            "8080/TCP",
            All,
            vec!["8080/TCP"],
        ),
        (
            "no port at all",
            json!({"fromEntities": ["cluster"], "toPorts": [{"ports": []}]}),
            "8080/TCP",
            Nothing,
            vec!["-"],
        ),
        (
            "ICMP",
            json!({"fromEntities": ["cluster"], "icmps": [{"fields": [{"type": 8}]}]}),
            "8080/TCP",
            Nothing,
            vec!["ICMP"],
        ),
        (
            "one of two lists",
            json!({"fromEntities": ["cluster"], "toPorts": [{"ports": [{"port": "1"}]}, {"ports": [{"port": "8080"}]}]}),
            "8080/TCP",
            All,
            vec!["1/ANY", "8080/ANY"],
        ),
    ] {
        let answer = comes_in(rule, Some(port)).await;
        assert_eq!(answer.passes, expected, "{why}");
        assert_eq!(answer.into.rules[0].ports, texts, "{why}");
        assert!(!answer.into.filters, "{why}");
    }

    // It lets some requests through only, unless another rule lets them all.
    let ports = json!([{"port": "8080", "protocol": "TCP"}]);
    let looks = json!({"fromEntities": ["cluster"], "toPorts": [{"ports": ports, "rules": http}]});
    let answer = comes_in(looks.clone(), Some("8080/TCP")).await;
    assert_eq!((answer.passes, answer.into.filters), (All, true));
    assert!(answer.into.rules[0].filters);
    let both = ours(json!({"ingress": [looks, {"fromEntities": ["cluster"]}]}));
    let answer = case(both, Some("8080/TCP")).await;
    assert_eq!((answer.passes, answer.into.filters), (All, false));
    // Those about the DNS nearly always let every name through.
    let dns = json!({"dns": [{"matchPattern": "*"}]});
    let rule = json!({"fromEntities": ["cluster"], "toPorts": [{"ports": ports, "rules": dns}]});
    assert!(!comes_in(rule, Some("8080/TCP")).await.into.filters);
}

#[tokio::test(start_paused = true)]
async fn what_closes_a_direction() {
    let inside = json!([{"fromEntities": ["cluster"]}]);
    let outside = json!([{"fromEntities": ["world"]}]);
    let at = |port: &str| {
        let ports = json!([{"ports": [{"port": port, "protocol": "TCP"}]}]);
        json!([{"fromEntities": ["cluster"], "toPorts": ports}])
    };
    let unsure = json!([{"fromEntities": ["moon"]}]);
    for (why, spec, expected) in [
        ("no rule: nothing is closed", json!({}), All),
        ("nor with an empty list", json!({"ingress": []}), All),
        ("rules for what goes out", json!({"egress": [{}]}), All),
        (
            "one rule closes the rest",
            json!({"ingress": outside}),
            Nothing,
        ),
        (
            "unless it is told not to",
            json!({"ingress": outside, "enableDefaultDeny": {"ingress": false}}),
            All,
        ),
        (
            "what is told of the other way does not count",
            json!({"ingress": outside, "enableDefaultDeny": {"egress": false}}),
            Nothing,
        ),
        ("a refusal", json!({"ingressDeny": inside}), Nothing),
        (
            "a refusal of others closes too",
            json!({"ingressDeny": outside}),
            Nothing,
        ),
        (
            "unless it is told not to",
            json!({"ingressDeny": outside, "enableDefaultDeny": {"ingress": false}}),
            All,
        ),
        (
            "it wins",
            json!({"ingress": inside, "ingressDeny": inside}),
            Nothing,
        ),
        (
            "on its ports",
            json!({"ingress": inside, "ingressDeny": at("9090")}),
            Part,
        ),
        (
            "one that may be about it",
            json!({"ingress": inside, "ingressDeny": unsure}),
            Unknown,
        ),
        (
            "for other Pods",
            json!({"endpointSelector": {"matchLabels": {"app": "web"}}, "ingress": outside}),
            All,
        ),
        (
            "for these ones",
            json!({"endpointSelector": {"matchLabels": {"k8s:app": "api"}}, "ingress": outside}),
            Nothing,
        ),
        (
            "by a label Cilium does not keep: nobody",
            json!({"endpointSelector": {"matchLabels": {"pod-template-hash": HASH}}, "ingress": outside}),
            All,
        ),
    ] {
        let answer = case(ours(spec.clone()), None).await;
        assert_eq!(answer.passes, expected, "{why}: {spec}");
    }

    let denied = case(
        ours(json!({"ingress": inside, "ingressDeny": at("9090")})),
        None,
    )
    .await;
    assert_eq!(denied.into.open[0], "1-9089/TCP");
    let refusal = &denied.into.rules[0];
    assert_eq!((refusal.denies, refusal.passes), (true, Sure::Yes));
    let on_http = ours(json!({"ingress": inside, "ingressDeny": at("9090")}));
    assert_eq!(case(on_http, Some("8080/TCP")).await.passes, All);
}

#[tokio::test(start_paused = true)]
async fn beside_the_network_policies() {
    let deny = || ours(json!({"ingressDeny": [{"fromEntities": ["cluster"]}]}));
    let allow = || ours(json!({"ingress": [{"fromEntities": ["cluster"]}]}));
    let ask = async |policies: Vec<Value>, own: Vec<Value>| {
        cluster(usual_pods(), policies, own).usual(None).await
    };
    // What one opens is open, and a refusal wins over it.
    let closed = lets_in(json!([]));
    assert_eq!(ask(vec![closed.clone()], vec![allow()]).await.passes, All);
    let open = lets_in(json!([{}]));
    let answer = ask(vec![open.clone()], vec![deny()]).await;
    assert_eq!(answer.passes, Nothing);
    let names: Vec<&str> = answer
        .into
        .policies
        .iter()
        .map(|key| key.name.as_str())
        .collect();
    assert_eq!(names, ["api-ingress", "c"]);
    assert_eq!(
        answer.into.policies[1].kind,
        Kind::Resource(cilium_policies())
    );

    // A range of a NetworkPolicy does not mean a Pod either.
    let block = lets_in(json!([{"from": [{"ipBlock": {"cidr": "10.0.0.0/8"}}]}]));
    let answer = ask(vec![block], Vec::new()).await;
    assert_eq!(answer.passes, Nothing);
    let check = &answer.into.rules[0].checks[0];
    assert_eq!(check.hint, Some(CheckHint::BlockNotPods));

    // Both specs of one object count, and it is named once.
    let two = json!({
        "metadata": {"namespace": "payments", "name": "c"},
        "spec": {"endpointSelector": {}, "ingress": [{"fromEntities": ["world"]}]},
        "specs": [{"endpointSelector": {}, "ingress": [{"fromEntities": ["cluster"]}]}],
    });
    let answer = ask(Vec::new(), vec![two]).await;
    assert_eq!((answer.passes, answer.into.policies.len()), (All, 1));

    // One Cilium refused closes nothing, and is named.
    let mut invalid = ours(json!({"ingress": [{}]}));
    invalid["status"] = json!({"conditions": [{"type": "Valid", "status": "False"}]});
    let answer = ask(Vec::new(), vec![invalid]).await;
    assert_eq!((answer.passes, answer.into.why), (All, HalfWhy::NoPolicy));
    assert_eq!(answer.into.invalid[0].name, "c");
}

#[tokio::test(start_paused = true)]
async fn policies_of_the_whole_cluster() {
    let app = |labels: Value| json!({"matchLabels": labels});
    let nowhere = json!([{"fromEntities": ["world"]}]);
    for (why, spec, expected) in [
        (
            "for every Pod",
            json!({"endpointSelector": {}, "ingress": nowhere}),
            Nothing,
        ),
        (
            "for a namespace",
            json!({"endpointSelector": app(json!({OWN: "payments"})), "ingress": nowhere}),
            Nothing,
        ),
        (
            "for another one",
            json!({"endpointSelector": app(json!({OWN: "x"})), "ingress": nowhere}),
            All,
        ),
        (
            "an empty selector means the Pods of every namespace",
            json!({"endpointSelector": {}, "ingress": [{"fromEndpoints": [{}]}]}),
            All,
        ),
        (
            "and so do labels alone",
            json!({
                "endpointSelector": {},
                "ingress": [{"fromEndpoints": [app(json!({"app": "storefront"}))]}],
                "egress": [{"toEndpoints": [{}]}],
            }),
            All,
        ),
        (
            "for the Nodes themselves",
            json!({"nodeSelector": {}, "ingress": nowhere}),
            All,
        ),
    ] {
        let answer = case(clusterwide(spec), None).await;
        assert_eq!(answer.passes, expected, "{why}");
    }
    let closed = json!({"endpointSelector": {}, "ingress": nowhere});
    let answer = case(clusterwide(closed), None).await;
    let key = ObjectKey::cluster(Kind::Resource(cilium_cluster_policies()), "w");
    assert_eq!(answer.into.policies, [key]);
}

#[tokio::test(start_paused = true)]
async fn where_a_pod_goes() {
    let to_api = async |rule: Value| case(out(rule), None).await.passes;
    let service =
        |name: &str| json!({"k8sService": {"serviceName": name, "namespace": "payments"}});
    assert_eq!(
        to_api(json!({"toFQDNs": [{"matchName": "a.example"}]})).await,
        Nothing
    );
    assert_eq!(
        to_api(json!({"toServices": [service("api")]})).await,
        Unknown
    );
    assert_eq!(to_api(json!({"toCIDR": ["0.0.0.0/0"]})).await, Nothing);
    assert_eq!(to_api(json!({"toEntities": ["cluster"]})).await, All);

    // Through the Service the rule names, it is known.
    let mut through = cluster(
        usual_pods(),
        Vec::new(),
        vec![out(json!({"toServices": [service("api")]}))],
    );
    let ports = json!([{"port": 80, "targetPort": 8080}]);
    let spec = json!({"selector": {"app": "api"}, "ports": ports});
    through.objects.push((
        "/api/v1/namespaces/payments/services/api".to_string(),
        json!({"metadata": {"namespace": "payments", "name": "api"}, "spec": spec}),
    ));
    let from = workload("shop", "storefront");
    let answer = through
        .between(
            from.clone(),
            super::service("payments", "api"),
            Some("80/TCP"),
        )
        .await;
    assert_eq!(answer.passes, All);
    assert_eq!(answer.out.rules[0].checks[0].what, CheckWhat::Service);

    for (rule, to, expected) in [
        (json!({"toEntities": ["world"]}), "203.0.113.7", All),
        (
            json!({"toEntities": ["world-ipv6"]}),
            "203.0.113.7",
            Nothing,
        ),
        (json!({"toEntities": ["cluster"]}), "203.0.113.7", Nothing),
        (
            json!({"toEntities": ["kube-apiserver"]}),
            "203.0.113.7",
            Unknown,
        ),
        (json!({"toCIDR": ["203.0.113.0/24"]}), "203.0.113.7", All),
        (json!({"toCIDR": ["203.0.113.7"]}), "203.0.113.7", All),
        (
            json!({"toCIDRSet": [{"cidr": "203.0.113.0/24", "except": ["203.0.113.7/32"]}]}),
            "203.0.113.7",
            Nothing,
        ),
        (
            json!({"toCIDRSet": [{"cidrGroupRef": "vpn"}]}),
            "203.0.113.7",
            Unknown,
        ),
        (
            json!({"toFQDNs": [{"matchPattern": "*.example"}]}),
            "203.0.113.7",
            Unknown,
        ),
        (json!({"toGroups": [{"aws": {}}]}), "203.0.113.7", Unknown),
        (json!({"toEndpoints": [{}]}), "203.0.113.7", Nothing),
        // Its own Node: a range does not mean it, and what goes to it can be closed.
        (json!({"toEntities": ["host"]}), "192.168.0.1", All),
        (
            json!({"toCIDR": ["192.168.0.0/16"]}),
            "192.168.0.1",
            Nothing,
        ),
    ] {
        let cluster = cluster(usual_pods(), Vec::new(), vec![out(rule.clone())]);
        let answer = cluster.between(from.clone(), address(to), None).await;
        assert_eq!(answer.passes, expected, "{rule} to {to}");
    }
}

#[tokio::test(start_paused = true)]
async fn pods_on_the_network_of_their_node() {
    let host = |node: &str, address: &str| {
        Built::new("shop", "agent", &[("app", "agent")]).host_network(node, address)
    };
    let everybody = ours(json!({"ingress": [{"fromEndpoints": [{"matchExpressions": [
        {"key": OWN, "operator": "Exists"},
    ]}]}]}));
    let ask = async |agent: Built, own: Value| {
        let cluster = cluster(vec![agent, api()], Vec::new(), vec![own]);
        let to = workload("payments", "api");
        cluster.between(workload("shop", "agent"), to, None).await
    };
    // From the Node of the Pod, it is always open; from another one, it is not a Pod.
    let here = ask(host("node-a", "192.168.0.1"), everybody.clone()).await;
    assert_eq!((here.passes, here.into.why), (All, HalfWhy::ItsNode));
    let there = ask(host("node-b", "192.168.0.2"), everybody.clone()).await;
    assert_eq!(there.passes, Nothing);
    let last = there.into.rules[0].checks.last().expect("a line");
    assert_eq!(last.hint, Some(CheckHint::HostNetwork));
    let nodes = ours(json!({"ingress": [{"fromEntities": ["remote-node"]}]}));
    assert_eq!(ask(host("node-b", "192.168.0.2"), nodes).await.passes, All);

    // No policy for the Pods is about it: only one for the Nodes can be.
    let closed = json!({"endpointSelector": {}, "egress": [{}]});
    let answer = ask(host("node-b", "192.168.0.2"), clusterwide(closed)).await;
    assert_eq!(
        (answer.out.passes, answer.out.why),
        (All, HalfWhy::HostNetwork)
    );
    let nodes = json!({"nodeSelector": {}, "egress": [{}]});
    let answer = ask(host("node-b", "192.168.0.2"), clusterwide(nodes)).await;
    assert_eq!(answer.out.passes, Unknown);
}

#[tokio::test(start_paused = true)]
async fn a_label_cilium_does_not_keep() {
    let answer = comes_in(
        from_labels(json!({"pod-template-hash": HASH, OWN: "shop"})),
        None,
    )
    .await;
    assert_eq!(answer.passes, Nothing);
    let check = answer.into.rules[0].checks.last().expect("a line");
    assert_eq!(check.hint, Some(CheckHint::IgnoredLabel));
    assert_eq!(
        check.found.as_deref(),
        Some(format!("pod-template-hash={HASH}").as_str())
    );
    // `app.kubernetes.io/name` is kept.
    assert!(!super::super::cilium::is_ignored("app.kubernetes.io/name"));
    for key in [
        "kubernetes.io/os",
        "k8s.io/x",
        "beta.kubernetes.io/arch",
        "controller-uid",
    ] {
        assert!(super::super::cilium::is_ignored(key), "{key}");
    }
}

#[tokio::test(start_paused = true)]
async fn what_is_around_a_pod() {
    let spec = json!({
        "ingress": [
            {"fromEndpoints": [{"matchLabels": {OWN: "shop"}}]},
            {"fromEntities": ["world"], "toPorts": [{"ports": [{"port": "8080"}]}]},
        ],
        "ingressDeny": [{"fromEndpoints": [{"matchLabels": {"app": "old", OWN: "shop"}}]}],
        "egress": [{"toFQDNs": [{"matchName": "a.example"}]}],
    });
    let cluster = cluster(usual_pods(), Vec::new(), vec![ours(spec)]);
    let around = cluster.around(workload("payments", "api")).await;
    assert_eq!((around.into.passes, around.out.passes), (Part, Part));
    let rules = &around.into.rules;
    assert_eq!(
        rules.iter().map(|rule| rule.denies).collect::<Vec<_>>(),
        [true, false, false]
    );
    let now = |names: &[&str]| {
        Some(TalkNow::Pods {
            names: names.iter().map(|name| (*name).to_string()).collect(),
            more: 0,
            pods: u32::try_from(names.len()).expect("a few"),
        })
    };
    assert_eq!(
        (&rules[0].now, &rules[1].now),
        (&now(&[]), &now(&["storefront"]))
    );
    assert_eq!(around.out.rules[0].now, Some(TalkNow::Outside));
    let names = TalkPeer::Names {
        names: vec!["a.example".to_string()],
    };
    assert_eq!(around.out.rules[0].peer, names);

    // A refusal alone leaves the rest open, once it is told to.
    let spec = json!({
        "ingressDeny": [{"fromEntities": ["world"]}], "enableDefaultDeny": {"ingress": false},
        "egress": [{"toEntities": ["all"]}],
    });
    let cluster = super::cilium::cluster(usual_pods(), Vec::new(), vec![ours(spec)]);
    let around = cluster.around(workload("payments", "api")).await;
    assert_eq!((around.into.passes, around.out.passes), (Part, All));
}

#[tokio::test(start_paused = true)]
async fn what_is_asked_and_refused() {
    let closed = ours(json!({"ingress": [{}]}));
    let mut own = cluster(usual_pods(), Vec::new(), vec![closed.clone()]);
    let (answered, server) = own.ask(&usual_query()).await;
    assert!(answered.cilium);
    let mut asked: Vec<String> = Vec::new();
    for request in server.requests() {
        if request.path.contains("cilium.io") {
            assert_eq!(request.query_value("limit").as_deref(), Some("500"));
            asked.push(request.path);
        }
    }
    asked.sort();
    assert_eq!(
        asked,
        [
            CLUSTER_PATH.to_string(),
            own_path("payments"),
            own_path("shop")
        ]
    );

    // Those of the cluster can open as well as refuse.
    own.refused = vec![CLUSTER_PATH.to_string()];
    let (answered, _) = own.ask(&usual_query()).await;
    let gaps: Vec<(&str, Option<&str>)> = answered
        .gaps
        .iter()
        .map(|gap| (gap.resource.as_str(), gap.namespace.as_deref()))
        .collect();
    assert_eq!(gaps, [("ciliumclusterwidenetworkpolicies.cilium.io", None)]);
    assert_eq!(own.usual(None).await.passes, Unknown);
    // But nothing opens what is refused.
    let deny = ours(json!({"ingressDeny": [{"fromEntities": ["cluster"]}]}));
    let mut denied = cluster(usual_pods(), Vec::new(), vec![deny]);
    denied.refused = vec![CLUSTER_PATH.to_string()];
    let answer = denied.usual(None).await;
    assert_eq!((answer.passes, answer.into.why), (Nothing, HalfWhy::Rules));
}

#[tokio::test(start_paused = true)]
async fn policies_left_behind_do_not_count() {
    let agent = |name: &str| {
        let owner = json!([{"kind": "DaemonSet", "name": name, "uid": UID, "controller": true}]);
        Built::new("kube-system", name, &[]).set("/metadata/ownerReferences", owner)
    };
    for (agents, expected) in [
        (vec![], Nothing),
        (vec!["cilium"], Nothing),
        (vec!["anetd"], Nothing),
        (vec!["calico-node"], All),
        (vec!["calico-node", "cilium"], Nothing),
        // It applies nothing: it does not replace it.
        (vec!["kube-flannel-ds"], Nothing),
    ] {
        let mut pods = usual_pods();
        pods.extend(agents.iter().map(|name| agent(name)));
        let closed = ours(json!({"ingress": [{}]}));
        let cluster = cluster(pods, Vec::new(), vec![closed]);
        assert_eq!(cluster.usual(None).await.passes, expected, "{agents:?}");
    }
}
