//! The table of cases of the semantics, then the reads and what is refused, over
//! `FakeApiServer`.

use std::net::IpAddr;

use kd_api::freshness::Freshness;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::talk::{
    CheckHint, CheckWhat, HalfWhy, SideState, Sure, TalkAnswer, TalkAround, TalkBetween, TalkDns,
    TalkEnd, TalkNamespaces, TalkNow, TalkPass, TalkPeer, TalkPort, TalkProtocol, TalkQuery,
};
use kd_api::{Kind, ObjectKey, Scope};
use serde_json::{Value, json};

use TalkPass::{All, Nothing, Some as Part, Unknown};

use super::*;
use crate::decode_pod::decode_pod;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::model::Interner;

mod cilium;

const UID: &str = "11111111-2222-3333-4444-555555555555";
const HASH: &str = "7d9f8b6c5d";

// ------------------------------------------------------------------ the cluster of a test

/// A Pod as the API server gives it.
struct Built(Value);

impl Built {
    /// The Pod `name` of the Deployment `workload`, with `labels`.
    fn new(namespace: &str, workload: &str, labels: &[(&str, &str)]) -> Built {
        let mut all = json!({"pod-template-hash": HASH});
        for (key, value) in labels {
            all[*key] = json!(value);
        }
        Built(json!({
            "kind": "Pod",
            "metadata": {
                "namespace": namespace, "name": format!("{workload}-{HASH}-aaaaa"), "uid": UID,
                "creationTimestamp": "2026-11-01T00:00:00Z", "labels": all,
                "ownerReferences": [{
                    "kind": "ReplicaSet", "name": format!("{workload}-{HASH}"), "uid": UID,
                    "controller": true,
                }],
            },
            "spec": {"nodeName": "node-a", "containers": [{"name": "main"}]},
            "status": {"phase": "Running", "podIP": "10.0.0.1", "hostIP": "192.168.0.1"},
        }))
    }

    fn set(mut self, pointer: &str, value: Value) -> Built {
        let (parent, field) = pointer.rsplit_once('/').expect("a pointer");
        self.0.pointer_mut(parent).expect("the parent")[field] = value;
        self
    }

    fn named(self, end: &str) -> Built {
        let name = self.0["metadata"]["name"].as_str().expect("a name");
        let name = name.replace("aaaaa", end);
        self.set("/metadata/name", json!(name))
    }

    /// Declares ports: `http 8080/TCP` or `53/UDP`.
    fn ports(self, ports: &[&str]) -> Built {
        let ports: Vec<Value> = ports
            .iter()
            .map(|text| {
                let (name, port) = text.split_once(' ').unwrap_or(("", text));
                let port = TalkPort::parse(port).expect("a port");
                let protocol = port.protocol.as_str();
                json!({"name": name, "containerPort": port.number, "protocol": protocol})
            })
            .collect();
        self.set("/spec/containers/0/ports", json!(ports))
    }

    fn address(self, address: &str) -> Built {
        self.set("/status/podIP", json!(address))
    }

    fn host_network(self, node: &str, address: &str) -> Built {
        self.set("/spec/hostNetwork", json!(true))
            .set("/spec/nodeName", json!(node))
            .set("/status/hostIP", json!(address))
            .address(address)
    }
}

/// `storefront` of `shop`.
fn storefront() -> Built {
    Built::new(
        "shop",
        "storefront",
        &[("app", "storefront"), ("tier", "web")],
    )
    .address("10.0.0.1")
}

/// `api` of `payments`.
fn api() -> Built {
    Built::new("payments", "api", &[("app", "api")])
        .address("10.0.0.2")
        .ports(&["http 8080/TCP", "metrics 9090/TCP"])
}

fn policy(namespace: &str, name: &str, spec: Value) -> Value {
    json!({"metadata": {"namespace": namespace, "name": name}, "spec": spec})
}

/// A policy of `payments` for all its Pods, with the rules `ingress`.
fn lets_in(ingress: Value) -> Value {
    policy(
        "payments",
        "api-ingress",
        json!({"podSelector": {}, "policyTypes": ["Ingress"], "ingress": ingress}),
    )
}

/// A policy of `shop` for all its Pods, with the rules `egress`.
fn lets_out(egress: Value) -> Value {
    policy(
        "shop",
        "shop-egress",
        json!({"podSelector": {}, "policyTypes": ["Egress"], "egress": egress}),
    )
}

/// What a cluster holds.
#[derive(Default)]
struct Cluster {
    pods: Vec<Value>,
    policies: Vec<Value>,
    /// Labels of the namespaces beside their name.
    labels: Vec<(&'static str, Value)>,
    /// Other objects, by path.
    objects: Vec<(String, Value)>,
    /// Paths that answer 403.
    refused: Vec<String>,
    /// The namespaces whose Pods are not read as those of the others are.
    pods_read: Vec<(&'static str, Freshness)>,
    kinds: KindList,
}

fn listed(items: Vec<Value>, next: &str) -> FakeResponse {
    let list = json!({"kind": "List", "metadata": {"continue": next}, "items": items});
    FakeResponse::json(200, &list.to_string())
}

fn found(object: &Value) -> FakeResponse {
    let mut object = object.clone();
    if object.get("kind").is_none() {
        object["kind"] = json!("Object");
    }
    FakeResponse::json(200, &object.to_string())
}

fn policies_path(namespace: &str) -> String {
    format!("/apis/networking.k8s.io/v1/namespaces/{namespace}/networkpolicies")
}

impl Cluster {
    fn new(pods: Vec<Built>, policies: Vec<Value>) -> Cluster {
        Cluster {
            pods: pods.into_iter().map(|pod| pod.0).collect(),
            policies,
            kinds: KindList {
                discovered_at: Some(1),
                ..KindList::default()
            },
            ..Cluster::default()
        }
    }

    fn state(&self) -> State {
        let mut interner = Interner::default();
        let mut state = State::default();
        for pod in &self.pods {
            state.upsert_pod(decode_pod(&pod.to_string(), &mut interner).expect("a Pod"));
        }
        let everywhere = Scope {
            kind: Kind::Pod,
            namespace: None,
        };
        state.set_freshness(everywhere, Freshness::Live);
        for (namespace, freshness) in &self.pods_read {
            let scope = Scope {
                kind: Kind::Pod,
                namespace: Some(namespace.to_string()),
            };
            state.set_freshness(scope, freshness.clone());
        }
        state
    }

    fn server(&self) -> FakeApiServer {
        let server = FakeApiServer::new();
        for path in &self.refused {
            let refused = FakeResponse::kube_status(403, "Forbidden", "no");
            server.always(RouteMatch::get(path), refused);
        }
        let is_open = |path: &String| !self.refused.contains(path);
        let mut routes: Vec<(String, FakeResponse)> = self
            .objects
            .iter()
            .map(|(path, object)| (path.clone(), found(object)))
            .collect();
        for namespace in ["shop", "payments", "kube-system"] {
            let own = |object: &&Value| object["metadata"]["namespace"] == namespace;
            let policies = self.policies.iter().filter(own).cloned().collect();
            routes.push((policies_path(namespace), listed(policies, "")));
            let labels = self.labels.iter().find(|(name, _)| *name == namespace);
            let labels = labels.map_or(json!({}), |(_, labels)| labels.clone());
            let object = json!({"metadata": {"name": namespace, "labels": labels}});
            routes.push((format!("/api/v1/namespaces/{namespace}"), found(&object)));
        }
        for pod in &self.pods {
            let namespace = pod["metadata"]["namespace"].as_str().expect("a namespace");
            let name = pod["metadata"]["name"].as_str().expect("a name");
            routes.push((
                format!("/api/v1/namespaces/{namespace}/pods/{name}"),
                found(pod),
            ));
        }
        for (path, response) in routes {
            if is_open(&path) {
                server.always(RouteMatch::get(&path), response);
            }
        }
        server
    }

    /// The answer to `query`, as the host gets it.
    async fn ask(&self, query: &TalkQuery) -> (Answered, FakeApiServer) {
        let (server, state) = (self.server(), self.state());
        let others = OtherKinds::served(&self.kinds);
        let mut facts = read(&server, &Wanted::of(query, &state), &others).await;
        let pods = facts.missing_pods(query, &state);
        facts.absorb(read_pods(&server, &pods).await);
        assert!(facts.missing_pods(query, &state).is_empty());
        assert!(facts.missing(Wanted::of(query, &state)).is_empty());
        (answer(query, &facts, &state), server)
    }

    async fn between(&self, from: TalkEnd, to: TalkEnd, port: Option<&str>) -> TalkBetween {
        let port = port.map(|port| TalkPort::parse(port).expect("a port"));
        let query = TalkQuery::Between {
            from: Some(from),
            to: Some(to),
            port,
        };
        let answered = self.ask(&query).await.0;
        match answered.answer.expect("an answer") {
            TalkAnswer::Between(between) => *between,
            TalkAnswer::Around(_) => panic!("not the question"),
        }
    }

    /// `storefront` to `api`.
    async fn usual(&self, port: Option<&str>) -> TalkBetween {
        self.between(
            workload("shop", "storefront"),
            workload("payments", "api"),
            port,
        )
        .await
    }

    async fn around(&self, who: TalkEnd) -> TalkAround {
        let query = TalkQuery::Around { who: Some(who) };
        match self.ask(&query).await.0.answer.expect("an answer") {
            TalkAnswer::Around(around) => *around,
            TalkAnswer::Between(_) => panic!("not the question"),
        }
    }
}

fn object(plural: &str, group: &str, namespace: &str, name: &str) -> TalkEnd {
    let kind = Kind::Resource(ResourceId::of(group, plural));
    TalkEnd::Object {
        key: ObjectKey::namespaced(kind, namespace, name),
    }
}

fn workload(namespace: &str, name: &str) -> TalkEnd {
    object("deployments", "apps", namespace, name)
}

fn service(namespace: &str, name: &str) -> TalkEnd {
    object("services", "", namespace, name)
}

fn pod(namespace: &str, name: &str) -> TalkEnd {
    TalkEnd::Object {
        key: ObjectKey::namespaced(Kind::Pod, namespace, name),
    }
}

fn address(text: &str) -> TalkEnd {
    TalkEnd::Address {
        address: text.parse::<IpAddr>().expect("an address"),
    }
}

// ------------------------------------------------------------------ the table

/// `storefront` (`app=storefront`, `tier=web`, in `shop`, whose label is `team=web`) to `api`
/// (`app=api`, ports `http 8080` and `metrics 9090`, in `payments`) through one policy.
async fn case(policy: Value, port: Option<&str>) -> TalkBetween {
    let mut cluster = Cluster::new(vec![storefront(), api()], vec![policy]);
    cluster.labels = vec![
        ("shop", json!({"team": "web"})),
        ("payments", json!({"team": "money"})),
    ];
    cluster.usual(port).await
}

#[tokio::test(start_paused = true)]
async fn what_a_policy_leaves_out() {
    let ours = |spec: Value| policy("payments", "p", spec);
    let theirs = |spec: Value| policy("shop", "p", spec);
    let everybody = json!([{}]);
    for (why, policy, expected) in [
        (
            "no policyTypes: what comes in",
            ours(json!({"podSelector": {}})),
            Nothing,
        ),
        (
            "no podSelector: every Pod",
            ours(json!({"policyTypes": ["Ingress"]})),
            Nothing,
        ),
        ("an empty spec", ours(json!({})), Nothing),
        (
            "no policyTypes: not what goes out",
            theirs(json!({"podSelector": {}})),
            All,
        ),
        (
            "nor with an empty egress",
            theirs(json!({"egress": []})),
            All,
        ),
        (
            "nor with policyTypes empty",
            theirs(json!({"policyTypes": []})),
            All,
        ),
        (
            "but with one egress rule",
            theirs(json!({"egress": [{"ports": [{"port": 53, "protocol": "UDP"}]}]})),
            Part,
        ),
        (
            "Egress alone, no rule",
            theirs(json!({"policyTypes": ["Egress"]})),
            Nothing,
        ),
        (
            "Egress alone leaves what comes in",
            ours(json!({"policyTypes": ["Egress"]})),
            All,
        ),
        (
            "a section its policyTypes do not name does not count",
            theirs(json!({"policyTypes": ["Ingress"], "egress": [{"ports": [{"port": 1}]}]})),
            All,
        ),
        (
            "a policy for other Pods",
            ours(json!({"podSelector": {"matchLabels": {"app": "web"}}})),
            All,
        ),
        (
            "a policy for these Pods",
            ours(json!({"podSelector": {"matchLabels": {"app": "api"}}})),
            Nothing,
        ),
        ("ingress null", ours(json!({"ingress": null})), Nothing),
        (
            "one empty rule: everybody",
            ours(json!({"ingress": everybody})),
            All,
        ),
        ("from empty", lets_in(json!([{"from": []}])), All),
        (
            "from null",
            lets_in(json!([{"from": null, "ports": null}])),
            All,
        ),
        (
            "ports empty",
            lets_in(json!([{"from": [{"podSelector": {}}], "ports": []}])),
            Nothing,
        ),
        ("to empty", lets_out(json!([{"to": []}])), All),
        ("no rule out", lets_out(json!([])), Nothing),
    ] {
        assert_eq!(case(policy, None).await.passes, expected, "{why}");
    }
}

#[tokio::test(start_paused = true)]
async fn whom_a_rule_lets_in() {
    let labels = |pairs: Value| json!({"matchLabels": pairs});
    let ours = labels(json!({"kubernetes.io/metadata.name": "shop"}));
    let web = labels(json!({"team": "web"}));
    let store = labels(json!({"app": "storefront"}));
    let term = |key: &str, operator: &str, values: &[&str]| {
        let term = json!({"key": key, "operator": operator, "values": values});
        json!({"matchExpressions": [term]})
    };
    for (why, from, expected) in [
        (
            "Pods alone: of the namespace of the policy",
            json!([{"podSelector": store}]),
            Nothing,
        ),
        (
            "all the Pods of that namespace",
            json!([{"podSelector": {}}]),
            Nothing,
        ),
        ("every namespace", json!([{"namespaceSelector": {}}]), All),
        (
            "a namespace by its name",
            json!([{"namespaceSelector": ours}]),
            All,
        ),
        (
            "a namespace by a label",
            json!([{"namespaceSelector": web}]),
            All,
        ),
        (
            "both in one entry: both count",
            json!([{"namespaceSelector": ours, "podSelector": labels(json!({"app": "other"}))}]),
            Nothing,
        ),
        (
            "both in one entry",
            json!([{"namespaceSelector": ours, "podSelector": store}]),
            All,
        ),
        (
            "in two entries: one is enough",
            json!([{"namespaceSelector": ours}, {"podSelector": labels(json!({"app": "other"}))}]),
            All,
        ),
        (
            "every namespace, with a label",
            json!([{"namespaceSelector": {}, "podSelector": store}]),
            All,
        ),
        (
            "two labels, one wrong",
            json!([{
                "namespaceSelector": {},
                "podSelector": labels(json!({"app": "storefront", "tier": "front"})),
            }]),
            Nothing,
        ),
        (
            "In",
            json!([{"namespaceSelector": term("team", "In", &["web", "x"])}]),
            All,
        ),
        (
            "NotIn",
            json!([{"namespaceSelector": term("team", "NotIn", &["web"])}]),
            Nothing,
        ),
        (
            "NotIn without the label",
            json!([{"namespaceSelector": term("none", "NotIn", &["web"])}]),
            All,
        ),
        (
            "Exists",
            json!([{"namespaceSelector": term("team", "Exists", &[])}]),
            All,
        ),
        (
            "DoesNotExist",
            json!([{"namespaceSelector": term("team", "DoesNotExist", &[])}]),
            Nothing,
        ),
        (
            "a range without the address of the Pod",
            json!([{"ipBlock": {"cidr": "172.16.0.0/12"}}]),
            Nothing,
        ),
        (
            "a range with it: it depends on the plugin",
            json!([{"ipBlock": {"cidr": "10.0.0.0/8"}}]),
            Unknown,
        ),
        (
            "a range that leaves it out",
            json!([{"ipBlock": {"cidr": "10.0.0.0/8", "except": ["10.0.0.0/24"]}}]),
            Nothing,
        ),
        (
            "an unsure entry beside a sure one",
            json!([{"ipBlock": {"cidr": "10.0.0.0/8"}}, {"namespaceSelector": {}}]),
            All,
        ),
        ("an entry nobody can read", json!([{}]), Unknown),
    ] {
        let policy = lets_in(json!([{"from": from}]));
        assert_eq!(case(policy, None).await.passes, expected, "{why}");
    }
}

#[tokio::test(start_paused = true)]
async fn on_which_ports() {
    let to_api = json!([{
        "namespaceSelector": {}, "podSelector": {"matchLabels": {"app": "api"}},
    }]);
    for (why, ports, asked, expected) in [
        ("the port", json!([{"port": 8080}]), Some("8080"), All),
        (
            "another one",
            json!([{"port": 8080}]),
            Some("9090"),
            Nothing,
        ),
        (
            "TCP when no protocol is said",
            json!([{"port": 8080}]),
            Some("8080/UDP"),
            Nothing,
        ),
        (
            "one of two",
            json!([{"port": 1}, {"port": 8080}]),
            Some("8080"),
            All,
        ),
        (
            "all of a protocol",
            json!([{"protocol": "UDP"}]),
            Some("53/UDP"),
            All,
        ),
        (
            "and no other",
            json!([{"protocol": "UDP"}]),
            Some("53/TCP"),
            Nothing,
        ),
        (
            "SCTP",
            json!([{"protocol": "SCTP", "port": 9}]),
            Some("9/SCTP"),
            All,
        ),
        (
            "the first of a range",
            json!([{"port": 8000, "endPort": 8080}]),
            Some("8000"),
            All,
        ),
        (
            "the last of a range",
            json!([{"port": 8000, "endPort": 8080}]),
            Some("8080"),
            All,
        ),
        (
            "past a range",
            json!([{"port": 8000, "endPort": 8080}]),
            Some("8081"),
            Nothing,
        ),
        ("a name", json!([{"port": "http"}]), Some("8080"), All),
        (
            "a name of another port",
            json!([{"port": "http"}]),
            Some("9090"),
            Nothing,
        ),
        (
            "a name no port has",
            json!([{"port": "grpc"}]),
            Some("8080"),
            Nothing,
        ),
        (
            "a name of the other protocol",
            json!([{"port": "http", "protocol": "UDP"}]),
            Some("8080/UDP"),
            Nothing,
        ),
        (
            "a number written as a name",
            json!([{"port": "8080"}]),
            Some("8080"),
            Nothing,
        ),
        ("some of all", json!([{"port": 8080}]), None, Part),
        (
            "a protocol of all",
            json!([{"protocol": "TCP"}]),
            None,
            Part,
        ),
        (
            "the three protocols",
            json!([{"protocol": "TCP"}, {"protocol": "UDP"}, {"protocol": "SCTP"}]),
            None,
            All,
        ),
        ("no name of all", json!([{"port": "grpc"}]), None, Nothing),
    ] {
        // The port is one of the Pod that is reached, on both sides.
        let out = case(lets_out(json!([{"to": to_api, "ports": ports}])), asked).await;
        assert_eq!(out.passes, expected, "out, {why}");
        let everybody = json!([{"namespaceSelector": {}}]);
        let into = case(lets_in(json!([{"from": everybody, "ports": ports}])), asked).await;
        assert_eq!(into.passes, expected, "in, {why}");
    }
}

#[tokio::test(start_paused = true)]
async fn both_halves_must_open_the_same_port() {
    let pods = || vec![storefront(), api()];
    let on = |port: u16| json!([{"ports": [{"port": port}]}]);
    let apart = Cluster::new(pods(), vec![lets_out(on(5432)), lets_in(on(8080))]);
    let answer = apart.usual(None).await;
    assert_eq!((answer.out.passes, answer.into.passes), (Part, Part));
    assert_eq!(answer.passes, Nothing);
    assert_eq!(answer.out.open, ["5432/TCP"]);

    let shared = json!([{"ports": [{"port": 80, "endPort": 8080}]}]);
    let shared = Cluster::new(pods(), vec![lets_out(shared), lets_in(on(8080))]);
    let answer = shared.usual(None).await;
    assert_eq!(
        (answer.passes, answer.open),
        (Part, vec!["8080/TCP".to_string()])
    );

    // A closed half is enough, whatever the other one says.
    let closed = Cluster::new(pods(), vec![lets_out(json!([])), lets_in(json!([{}]))]);
    let answer = closed.usual(Some("8080")).await;
    assert_eq!((answer.out.passes, answer.into.passes), (Nothing, All));
    assert_eq!(answer.passes, Nothing);
}

#[tokio::test(start_paused = true)]
async fn policies_add_up() {
    let web = json!([{"from": [{"namespaceSelector": {"matchLabels": {"team": "web"}}}]}]);
    let deny = policy("payments", "default-deny", json!({"podSelector": {}}));
    let mut cluster = Cluster::new(vec![storefront(), api()], vec![deny, lets_in(web)]);
    cluster.labels = vec![("shop", json!({"team": "web"}))];
    let answer = cluster.usual(None).await;
    assert_eq!(answer.passes, All);
    assert_eq!(answer.out.why, HalfWhy::NoPolicy);
    assert_eq!(answer.into.why, HalfWhy::Rules);
    let names: Vec<&str> = answer
        .into
        .policies
        .iter()
        .map(|key| key.name.as_str())
        .collect();
    assert_eq!(names, ["default-deny", "api-ingress"]);
    // The rule that lets through comes first, the policy without a rule last.
    let rules: Vec<(&str, Sure)> = answer
        .into
        .rules
        .iter()
        .map(|rule| (rule.policy.name.as_str(), rule.passes))
        .collect();
    assert_eq!(
        rules,
        [("api-ingress", Sure::Yes), ("default-deny", Sure::No)]
    );
    assert_eq!(
        answer.into.rules.last().map(|rule| &rule.peer),
        Some(&TalkPeer::Nobody)
    );
}

// ------------------------------------------------------------------ what misses

#[tokio::test(start_paused = true)]
async fn the_label_that_misses_is_named() {
    let shop = json!({"matchLabels": {"kubernetes.io/metadata.name": "shop"}});
    let front = json!({"matchLabels": {"app": "storefront", "tier": "front"}});
    let far = json!({"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "x"}},
        "podSelector": {"matchLabels": {"app": "nginx"}}});
    let answer = case(
        lets_in(json!([
            {"from": [far], "ports": [{"port": 8080}]},
            {"from": [{"namespaceSelector": shop, "podSelector": front}], "ports": [{"port": 8080}]},
        ])),
        None,
    )
    .await;
    assert_eq!(answer.passes, Nothing);
    let nearest = answer.into.rules.first().expect("a rule");
    assert!(nearest.near);
    assert_eq!(
        nearest.peer,
        TalkPeer::Pods {
            labels: vec!["app=storefront".to_string(), "tier=front".to_string()],
            namespaces: TalkNamespaces::Named {
                name: "shop".to_string()
            },
        },
    );
    let lines: Vec<(CheckWhat, &str, Option<&str>, Sure)> = nearest
        .checks
        .iter()
        .map(|check| {
            (
                check.what,
                check.wanted.as_str(),
                check.found.as_deref(),
                check.passes,
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (CheckWhat::Namespace, "shop", Some("shop"), Sure::Yes),
            (
                CheckWhat::Label,
                "app=storefront",
                Some("app=storefront"),
                Sure::Yes
            ),
            (CheckWhat::Label, "tier=front", Some("tier=web"), Sure::No),
            (
                CheckWhat::Port,
                "8080/TCP",
                Some("http 8080/TCP"),
                Sure::Yes
            ),
        ],
    );
    assert!(answer.into.rules.get(1).is_some_and(|rule| !rule.near));
}

#[tokio::test(start_paused = true)]
async fn what_the_reader_should_know_of_a_line() {
    // Without a namespace, a rule looks in its own.
    let answer = case(
        lets_in(json!([{"from": [{"podSelector": {"matchLabels": {"app": "storefront"}}}]}])),
        None,
    )
    .await;
    let rule = answer.into.rules.first().expect("a rule");
    assert!(rule.near);
    let check = rule.checks.first().expect("a line");
    assert_eq!(check.hint, Some(CheckHint::OwnNamespaceOnly));
    assert_eq!(
        (check.wanted.as_str(), check.found.as_deref()),
        ("payments", Some("shop"))
    );

    // A port nobody declares is open all the same; a name nobody has is not.
    for (ports, passes, hint, found) in [
        (
            json!([{"port": 5000}]),
            Sure::Yes,
            CheckHint::NotDeclared,
            None,
        ),
        (
            json!([{"port": "grpc"}]),
            Sure::No,
            CheckHint::NoSuchName,
            Some("http 8080/TCP, metrics 9090/TCP"),
        ),
    ] {
        let answer = case(lets_in(json!([{"ports": ports}])), None).await;
        let rule = answer.into.rules.first().expect("a rule");
        let check = rule.checks.first().expect("a line");
        assert_eq!((check.passes, check.hint.clone()), (passes, Some(hint)));
        assert_eq!(check.found.as_deref(), found);
    }
}

// ------------------------------------------------------------------ the ends

#[tokio::test(start_paused = true)]
async fn an_address_outside() {
    let only =
        |block: Value| lets_out(json!([{"to": [{"ipBlock": block}], "ports": [{"port": 443}]}]));
    let internet = json!({"cidr": "0.0.0.0/0", "except": ["169.254.0.0/16", "10.0.0.0/8"]});
    for (why, policy, to, port, expected) in [
        (
            "in the range",
            only(internet.clone()),
            "8.8.8.8",
            "443",
            All,
        ),
        (
            "on another port",
            only(internet.clone()),
            "8.8.8.8",
            "80",
            Nothing,
        ),
        (
            "taken out of the range",
            only(internet.clone()),
            "169.254.169.254",
            "443",
            Nothing,
        ),
        (
            "of the other family",
            only(internet),
            "2001:db8::1",
            "443",
            Nothing,
        ),
        (
            "Pods are not addresses",
            lets_out(json!([{"to": [{"namespaceSelector": {}}]}])),
            "8.8.8.8",
            "443",
            Nothing,
        ),
        (
            "an address has no port name",
            lets_out(json!([{"ports": [{"port": "https"}]}])),
            "8.8.8.8",
            "443",
            Nothing,
        ),
        ("everybody", lets_out(json!([{}])), "8.8.8.8", "443", All),
        (
            "the Node of the Pod, always",
            lets_out(json!([])),
            "192.168.0.1",
            "443",
            All,
        ),
    ] {
        let cluster = Cluster::new(vec![storefront()], vec![policy]);
        let answer = cluster
            .between(workload("shop", "storefront"), address(to), Some(port))
            .await;
        assert_eq!(answer.passes, expected, "{why}");
        assert_eq!(answer.into.why, HalfWhy::Address);
    }
    // And from outside.
    let block = json!([{"from": [{"ipBlock": {"cidr": "203.0.113.0/24"}}]}]);
    let cluster = Cluster::new(vec![api()], vec![lets_in(block)]);
    for (from, expected) in [
        ("203.0.113.9", All),
        ("203.0.114.9", Nothing),
        ("192.168.0.1", All),
    ] {
        let answer = cluster
            .between(address(from), workload("payments", "api"), None)
            .await;
        assert_eq!(answer.passes, expected, "{from}");
        assert_eq!(answer.out.why, HalfWhy::Address);
    }
}

#[tokio::test(start_paused = true)]
async fn a_pod_on_the_network_of_its_node() {
    let everybody = || lets_in(json!([{"from": [{"namespaceSelector": {}}]}]));
    let on_host = |node: &str| {
        let pod = Built::new("shop", "storefront", &[("app", "storefront")]);
        pod.host_network(node, "192.168.0.7")
    };
    // The rules see it as a Pod or as its Node: only what both allow is sure.
    let cluster = Cluster::new(vec![on_host("node-b"), api()], vec![everybody()]);
    let answer = cluster.usual(None).await;
    assert_eq!(answer.passes, Unknown);
    assert!(answer.from.host_network);
    let rule = answer.into.rules.first().expect("a rule");
    assert_eq!(
        rule.checks.last().and_then(|check| check.hint.clone()),
        Some(CheckHint::HostNetwork)
    );

    let open = Cluster::new(vec![on_host("node-b"), api()], vec![lets_in(json!([{}]))]);
    assert_eq!(open.usual(None).await.passes, All);
    let closed = Cluster::new(vec![on_host("node-b"), api()], vec![lets_in(json!([]))]);
    assert_eq!(closed.usual(None).await.passes, Nothing);

    // On the Node of the Pod, it may be the Node itself, which always comes in.
    let same = Cluster::new(vec![on_host("node-a"), api()], vec![lets_in(json!([]))]);
    let answer = same.usual(None).await;
    assert_eq!(
        (answer.passes, answer.into.why),
        (Unknown, HalfWhy::ItsNode)
    );

    // Its own policies may not count either.
    let sender = Cluster::new(vec![on_host("node-b"), api()], vec![lets_out(json!([]))]);
    let answer = sender.usual(None).await;
    assert_eq!(
        (answer.passes, answer.out.why),
        (Unknown, HalfWhy::HostNetwork)
    );

    // Two ordinary Pods of the same Node have no way of their own.
    let ordinary = Cluster::new(vec![storefront(), api()], vec![lets_in(json!([]))]);
    assert_eq!(ordinary.usual(None).await.passes, Nothing);
}

#[tokio::test(start_paused = true)]
async fn a_pod_always_reaches_itself() {
    let deny = policy(
        "payments",
        "deny",
        json!({"policyTypes": ["Ingress", "Egress"]}),
    );
    let one = Cluster::new(vec![api()], vec![deny.clone()]);
    let answer = one
        .between(
            workload("payments", "api"),
            workload("payments", "api"),
            None,
        )
        .await;
    assert_eq!((answer.passes, answer.into.why), (All, HalfWhy::Itself));
    // Two Pods of one workload are two Pods.
    let two = Cluster::new(vec![api(), api().named("bbbbb")], vec![deny]);
    let answer = two
        .between(
            workload("payments", "api"),
            workload("payments", "api"),
            None,
        )
        .await;
    assert_eq!(answer.passes, Nothing);
    assert_ne!(answer.from.judged, answer.to.judged);
}

#[tokio::test(start_paused = true)]
async fn an_end_without_a_running_pod() {
    // Its Pod has ended: it has no network any more.
    let ended = api().set("/status/phase", json!("Succeeded"));
    let name = format!("api-{HASH}-aaaaa");
    let cluster = Cluster::new(vec![storefront(), ended], Vec::new());
    let answer = cluster
        .between(workload("shop", "storefront"), pod("payments", &name), None)
        .await;
    assert_eq!(
        (answer.passes, answer.to.state),
        (Unknown, SideState::Ended)
    );
    let answer = cluster
        .between(
            workload("shop", "storefront"),
            pod("payments", "other"),
            None,
        )
        .await;
    assert_eq!(answer.to.state, SideState::Gone);

    // A workload without a Pod is judged by its template.
    let mut stopped = Cluster::new(vec![storefront()], vec![lets_in(json!([]))]);
    let path = "/apis/apps/v1/namespaces/payments/deployments/api".to_string();
    let template = json!({
        "metadata": {"labels": {"app": "api"}},
        "spec": {"containers": [{"ports": [{"name": "http", "containerPort": 8080}]}]},
    });
    stopped.objects = vec![(path.clone(), json!({"spec": {"template": template}}))];
    let answer = stopped.usual(None).await;
    assert_eq!(answer.passes, Nothing);
    assert_eq!(
        (answer.to.state, answer.to.pods, answer.to.judged),
        (SideState::Known, 0, None)
    );
    assert_eq!(answer.to.ports.len(), 1);

    // It is gone, or it cannot be read.
    stopped.objects.clear();
    stopped.refused = vec![path];
    let answer = stopped.usual(None).await;
    let read = ChainRead::Forbidden {
        verb: "get".to_string(),
        resource: "deployments.apps".to_string(),
    };
    assert_eq!(
        (answer.passes, answer.to.state),
        (Unknown, SideState::Unread { read })
    );
}

/// The end of a namespace whose Pods the app was refused, or does not follow.
#[tokio::test(start_paused = true)]
async fn pods_that_were_not_read_are_not_absent() {
    let object = |path: &str, spec: Value| {
        let path = format!("/{path}");
        (path, json!({"spec": spec}))
    };
    let template = json!({"metadata": {"labels": {"app": "api"}}, "spec": {"containers": []}});
    let mut cluster = Cluster::new(vec![storefront()], Vec::new());
    cluster.objects = vec![
        object(
            "api/v1/namespaces/payments/services/api",
            json!({"selector": {"app": "api"}, "ports": [{"port": 80}]}),
        ),
        object(
            "api/v1/namespaces/payments/services/outside",
            json!({"ports": [{"port": 80}]}),
        ),
        object(
            "apis/apps/v1/namespaces/payments/deployments/api",
            json!({"template": template}),
        ),
    ];
    let refused = ChainRead::Forbidden {
        verb: "list".to_string(),
        resource: "pods".to_string(),
    };
    for (freshness, read) in [
        (Freshness::Forbidden { at: 1 }, refused),
        (Freshness::Untracked, ChainRead::Loading),
    ] {
        cluster.pods_read = vec![("payments", freshness)];
        let unread = SideState::Unread { read };
        for (end, expected) in [
            (service("payments", "api"), &unread),
            (workload("payments", "api"), &unread),
            (pod("payments", "api-0"), &unread),
            // Without a selector, no list of Pods would tell more.
            (service("payments", "outside"), &SideState::NoPods),
        ] {
            let from = workload("shop", "storefront");
            let answer = cluster.between(from, end.clone(), None).await;
            assert_eq!((answer.passes, &answer.to.state), (Unknown, expected));
            assert_eq!(cluster.around(end).await.who.state, *expected);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_pods_behind_a_service() {
    let path = "/api/v1/namespaces/payments/services/api".to_string();
    let web = json!({"spec": {
        "selector": {"app": "api"},
        "ports": [
            {"name": "web", "port": 80, "targetPort": "http"},
            {"name": "raw", "port": 9090},
            {"name": "lost", "port": 1, "targetPort": "nowhere"},
        ],
    }});
    let mut cluster = Cluster::new(
        vec![storefront(), api()],
        vec![lets_in(json!([{"ports": [{"port": 80}]}]))],
    );
    cluster.objects = vec![(path.clone(), web.clone())];
    let ask = async |cluster: &Cluster, port: Option<&str>| {
        cluster
            .between(
                workload("shop", "storefront"),
                service("payments", "api"),
                port,
            )
            .await
    };
    // The policies look at the port of the Pod, not at the one of the Service.
    let answer = ask(&cluster, Some("80")).await;
    assert_eq!(answer.passes, Nothing);
    assert_eq!(answer.pod_port.map(|port| port.number), Some(8080));
    let rule = answer.into.rules.first().expect("a rule");
    assert!(rule.near);
    let hint = CheckHint::ServicePort {
        service: 80,
        pod: 8080,
    };
    assert_eq!(
        rule.checks.first().and_then(|check| check.hint.clone()),
        Some(hint)
    );
    let ports: Vec<Option<u16>> = answer.to.ports.iter().map(|port| port.pod).collect();
    assert_eq!(ports, [Some(8080), Some(9090), None]);

    // "Every port" is every port of the Service.
    cluster.policies = vec![lets_in(
        json!([{"ports": [{"port": "http"}, {"port": 9090}]}]),
    )];
    assert_eq!(ask(&cluster, None).await.passes, All);
    cluster.policies = vec![lets_in(json!([{"ports": [{"port": "http"}]}]))];
    let answer = ask(&cluster, None).await;
    assert_eq!(
        (answer.passes, answer.open),
        (Part, vec!["8080/TCP".to_string()])
    );

    // Without a selector, the app does not know who is behind.
    cluster.objects = vec![(path, json!({"spec": {"ports": [{"port": 80}]}}))];
    let answer = ask(&cluster, None).await;
    assert_eq!(
        (answer.passes, answer.to.state),
        (Unknown, SideState::NoPods)
    );
}

#[tokio::test(start_paused = true)]
async fn pods_of_one_workload_with_other_labels() {
    let canary = api()
        .named("bbbbb")
        .set("/metadata/labels/track", json!("canary"))
        .set("/metadata/creationTimestamp", json!("2026-10-01T00:00:00Z"));
    let deny = policy(
        "payments",
        "deny-canary",
        json!({"podSelector": {"matchLabels": {"track": "canary"}}}),
    );
    let answer = Cluster::new(vec![storefront(), api(), canary], vec![deny])
        .usual(None)
        .await;
    assert_eq!((answer.passes, answer.to.pods), (All, 2));
    assert_eq!(answer.to.judged, Some(format!("api-{HASH}-aaaaa")));
    assert_eq!(answer.to.differ, [format!("api-{HASH}-bbbbb")]);
}

/// The Node of the Pod shown always reaches it, and not the Pods of the other Nodes.
#[tokio::test(start_paused = true)]
async fn pods_of_one_workload_on_two_nodes() {
    let elsewhere = api()
        .named("bbbbb")
        .set("/spec/nodeName", json!("node-b"))
        .set("/status/hostIP", json!("192.168.0.2"));
    let beside = api().named("ccccc");
    let cluster = Cluster::new(vec![api(), elsewhere, beside], vec![lets_in(json!([]))]);
    let answer = cluster
        .between(address("192.168.0.1"), workload("payments", "api"), None)
        .await;
    assert_eq!((answer.passes, answer.into.why), (All, HalfWhy::ItsNode));
    assert_eq!(answer.to.judged, Some(format!("api-{HASH}-aaaaa")));
    assert_eq!(answer.to.differ, [format!("api-{HASH}-bbbbb")]);
}

// ------------------------------------------------------------------ the DNS of the cluster

#[tokio::test(start_paused = true)]
async fn whether_the_dns_is_open() {
    let core_dns =
        || Built::new("kube-system", "coredns", &[("k8s-app", "kube-dns")]).ports(&["dns 53/UDP"]);
    let on_53 = json!([{"port": 53, "protocol": "UDP"}]);
    let closed = |server: Option<&str>| TalkDns::Closed {
        server: server.map(str::to_string),
    };
    for (why, dns, egress, expected) in [
        (
            "no rule",
            vec![core_dns()],
            json!([]),
            closed(Some("coredns")),
        ),
        (
            "another port",
            vec![core_dns()],
            json!([{"ports": [{"port": 5432}]}]),
            closed(Some("coredns")),
        ),
        (
            "its port, to everybody",
            vec![core_dns()],
            json!([{"ports": on_53}]),
            TalkDns::Open,
        ),
        (
            "its Pods",
            vec![core_dns()],
            json!([{"to": [{
                "namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "kube-system"}},
                "podSelector": {"matchLabels": {"k8s-app": "kube-dns"}},
            }], "ports": on_53}]),
            TalkDns::Open,
        ),
        (
            "a label of its namespace, which is not read",
            vec![core_dns()],
            json!([{"to": [{"namespaceSelector": {"matchLabels": {"name": "kube-system"}}}]}]),
            TalkDns::Unknown,
        ),
        (
            "a cache on each Node",
            vec![
                core_dns(),
                Built::new("kube-system", "cache", &[("k8s-app", "node-local-dns")]),
            ],
            json!([]),
            TalkDns::Unknown,
        ),
        ("not seen, no rule", Vec::new(), json!([]), closed(None)),
        (
            "not seen, its port",
            Vec::new(),
            json!([{"ports": on_53}]),
            TalkDns::Unknown,
        ),
        (
            "not seen, another port",
            Vec::new(),
            json!([{"ports": [{"port": 1}]}]),
            closed(None),
        ),
    ] {
        let mut pods = vec![storefront(), api()];
        pods.extend(dns);
        let answer = Cluster::new(pods, vec![lets_out(egress)]).usual(None).await;
        assert_eq!(answer.dns, expected, "{why}");
    }
    let free = Cluster::new(vec![storefront(), api()], Vec::new());
    assert_eq!(free.usual(None).await.dns, TalkDns::Open);
}

// ------------------------------------------------------------------ around one end

#[tokio::test(start_paused = true)]
async fn who_may_come_in_and_where_it_may_go() {
    let named = |name: &str| json!({"matchLabels": {"kubernetes.io/metadata.name": name}});
    let spec = json!({
        "podSelector": {"matchLabels": {"app": "api"}},
        "policyTypes": ["Ingress", "Egress"],
        "ingress": [
            {"from": [{"namespaceSelector": named("shop"),
                "podSelector": {"matchLabels": {"app": "storefront"}}}],
             "ports": [{"port": "http"}]},
            {"from": [{"podSelector": {"matchLabels": {"app": "nobody"}}}]},
        ],
        "egress": [
            {"to": [{"ipBlock": {"cidr": "10.20.0.0/16", "except": ["10.20.9.0/24"]}}]},
            {"to": [{"namespaceSelector": {"matchLabels": {"team": "data"}}}]},
        ],
    });
    let second = storefront().named("bbbbb");
    let cluster = Cluster::new(
        vec![storefront(), second, api()],
        vec![
            policy("payments", "api", spec),
            policy("payments", "deny", json!({})),
        ],
    );
    let around = cluster.around(workload("payments", "api")).await;
    assert_eq!((around.into.passes, around.out.passes), (Part, Part));
    let now = |half: &kd_api::talk::TalkHalf| -> Vec<Option<TalkNow>> {
        half.rules.iter().map(|rule| rule.now.clone()).collect()
    };
    let pods = |names: &[&str], pods: u32| {
        Some(TalkNow::Pods {
            names: names.iter().map(ToString::to_string).collect(),
            more: 0,
            pods,
        })
    };
    assert_eq!(
        now(&around.into),
        [pods(&["storefront"], 2), pods(&[], 0), None]
    );
    assert_eq!(around.into.rules[0].ports, ["http/TCP"]);
    // The labels of the other namespaces are not read: it says so rather than count.
    assert_eq!(
        now(&around.out),
        [Some(TalkNow::Outside), Some(TalkNow::Unknown)]
    );

    let free = Cluster::new(vec![api()], Vec::new());
    let around = free.around(workload("payments", "api")).await;
    assert_eq!(
        (around.into.passes, around.into.why),
        (All, HalfWhy::NoPolicy)
    );
    assert_eq!(around.dns, TalkDns::Open);
}

#[test]
fn the_ends_that_can_be_picked() {
    let bare = Built::new("shop", "x", &[])
        .set("/metadata/name", json!("debug"))
        .set("/metadata/ownerReferences", json!([]));
    let ended = Built::new("shop", "done", &[]).set("/status/phase", json!("Succeeded"));
    let pods = vec![
        storefront(),
        storefront().named("bbbbb"),
        api(),
        bare,
        ended,
    ];
    let state = Cluster::new(pods, Vec::new()).state();
    let expected = [
        workload("payments", "api"),
        pod("shop", "debug"),
        workload("shop", "storefront"),
    ];
    let found: Vec<TalkEnd> = choices(&state)
        .into_iter()
        .map(|key| TalkEnd::Object { key })
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn what_applies_the_policies() {
    let agent = |name: &str| {
        let owner = json!([{"kind": "DaemonSet", "name": name, "uid": UID, "controller": true}]);
        Built::new("kube-system", name, &[]).set("/metadata/ownerReferences", owner)
    };
    let seen = |names: &[&str]| {
        let pods = names.iter().map(|name| agent(name)).collect();
        let state = Cluster::new(pods, Vec::new()).state();
        ends::enforcer(&state).map(|found| (found.name, found.enforces))
    };
    assert_eq!(
        seen(&["calico-node"]),
        Some(("calico-node".to_string(), Sure::Yes))
    );
    assert_eq!(
        seen(&["aws-node", "aws-node-termination-handler", "cilium"]),
        Some(("cilium".to_string(), Sure::Yes)),
    );
    assert_eq!(
        seen(&["kube-flannel-ds"]),
        Some(("kube-flannel-ds".to_string(), Sure::No))
    );
    assert_eq!(
        seen(&["aws-node"]),
        Some(("aws-node".to_string(), Sure::Unknown))
    );
    assert_eq!(seen(&["kube-proxy"]), None);
}

// ------------------------------------------------------------------ the reads and the refusals

fn usual_query() -> TalkQuery {
    TalkQuery::Between {
        from: Some(workload("shop", "storefront")),
        to: Some(workload("payments", "api")),
        port: None,
    }
}

#[tokio::test(start_paused = true)]
async fn what_is_asked_and_nothing_else() {
    let dns = Built::new("kube-system", "coredns", &[("k8s-app", "kube-dns")]);
    let cluster = Cluster::new(vec![storefront(), api(), dns], vec![lets_in(json!([]))]);
    let (answered, server) = cluster.ask(&usual_query()).await;
    let mut asked: Vec<String> = server
        .requests()
        .iter()
        .map(|request| request.path.clone())
        .collect();
    asked.sort();
    assert_eq!(
        asked,
        [
            "/api/v1/namespaces/payments".to_string(),
            format!("/api/v1/namespaces/payments/pods/api-{HASH}-aaaaa"),
            "/api/v1/namespaces/shop".to_string(),
            format!("/api/v1/namespaces/shop/pods/storefront-{HASH}-aaaaa"),
            policies_path("payments"),
            policies_path("shop"),
        ],
    );
    for request in server.requests() {
        assert_eq!(request.method, http::Method::GET);
        assert_eq!(request.query_value("watch"), None);
        if request.path.ends_with("networkpolicies") {
            assert_eq!(request.query_value("limit").as_deref(), Some("500"));
        }
    }
    assert_eq!((answered.gaps.len(), answered.kinds_unknown), (0, false));
}

#[tokio::test(start_paused = true)]
async fn an_end_not_picked_asks_nothing_of_the_other() {
    let cluster = Cluster::new(vec![storefront(), api()], Vec::new());
    let query = TalkQuery::Between {
        from: None,
        to: None,
        port: None,
    };
    let (answered, server) = cluster.ask(&query).await;
    assert_eq!(answered.answer, None);
    assert!(server.requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn policies_that_cannot_be_read() {
    let forbidden = ChainRead::Forbidden {
        verb: "list".to_string(),
        resource: "networkpolicies.networking.k8s.io".to_string(),
    };
    let mut cluster = Cluster::new(vec![storefront(), api()], Vec::new());
    cluster.refused = vec![policies_path("payments")];
    let (answered, _) = cluster.ask(&usual_query()).await;
    let Some(TalkAnswer::Between(answer)) = answered.answer else {
        panic!("an answer");
    };
    assert_eq!(
        (answer.out.passes, answer.into.passes, answer.passes),
        (All, Unknown, Unknown)
    );
    let read = forbidden.clone();
    assert_eq!(answer.into.why, HalfWhy::Unread { read });
    let gap = answered.gaps.first().expect("a gap");
    assert_eq!(
        (gap.namespace.as_deref(), &gap.read),
        (Some("payments"), &forbidden)
    );

    // The half that was read is closed: the other one does not matter.
    cluster.policies = vec![lets_out(json!([]))];
    assert_eq!(cluster.usual(None).await.passes, Nothing);
}

#[tokio::test(start_paused = true)]
async fn a_namespace_whose_labels_cannot_be_read() {
    let team = json!([{"from": [{"namespaceSelector": {"matchLabels": {"team": "web"}}}]}]);
    let name = json!({"matchLabels": {"kubernetes.io/metadata.name": "shop"}});
    let mut cluster = Cluster::new(vec![storefront(), api()], vec![lets_in(team)]);
    cluster.refused = vec!["/api/v1/namespaces/shop".to_string()];
    let (answered, _) = cluster.ask(&usual_query()).await;
    let Some(TalkAnswer::Between(answer)) = answered.answer else {
        panic!("an answer");
    };
    assert_eq!(answer.passes, Unknown);
    let gaps: Vec<&str> = answered
        .gaps
        .iter()
        .map(|gap| gap.resource.as_str())
        .collect();
    assert_eq!(gaps, ["namespaces"]);

    // Its name is known without a read: the refusal changes nothing, and is not said.
    cluster.policies = vec![lets_in(json!([{"from": [{"namespaceSelector": name}]}]))];
    let (answered, _) = cluster.ask(&usual_query()).await;
    assert!(answered.gaps.is_empty());
    let Some(TalkAnswer::Between(answer)) = answered.answer else {
        panic!("an answer");
    };
    assert_eq!(answer.passes, All);
}

#[tokio::test(start_paused = true)]
async fn a_pod_whose_network_cannot_be_read() {
    let block = json!([{"from": [{"ipBlock": {"cidr": "172.16.0.0/12"}}]}]);
    let mut cluster = Cluster::new(vec![storefront(), api()], vec![lets_in(block)]);
    cluster.refused = vec![format!(
        "/api/v1/namespaces/shop/pods/storefront-{HASH}-aaaaa"
    )];
    let (answered, _) = cluster.ask(&usual_query()).await;
    let gap = answered.gaps.first().expect("a gap");
    assert_eq!(
        (gap.resource.as_str(), gap.namespace.as_deref()),
        ("pods", Some("shop"))
    );
    // Its address is not known: the range may hold it.
    let Some(TalkAnswer::Between(answer)) = answered.answer else {
        panic!("an answer");
    };
    assert_eq!(answer.passes, Unknown);
}

#[tokio::test(start_paused = true)]
async fn a_list_that_is_cut_proves_nothing() {
    let state = Cluster::new(vec![storefront(), api()], Vec::new()).state();
    for (policies, expected) in [
        (vec![], Unknown),
        (vec![lets_in(json!([]))], Unknown),
        // What is open stays open: another policy only adds to it.
        (vec![lets_in(json!([{}]))], All),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get(&policies_path("payments")),
            listed(policies, "more"),
        );
        server.always(
            RouteMatch::get(&policies_path("shop")),
            listed(Vec::new(), ""),
        );
        let facts = read(
            &server,
            &Wanted::of(&usual_query(), &state),
            &OtherKinds::served(&KindList::default()),
        )
        .await;
        let answered = answer(&usual_query(), &facts, &state);
        let gap = answered.gaps.first().expect("a gap");
        assert_eq!(gap.read, ChainRead::Listed);
        assert!(answered.kinds_unknown);
        let Some(TalkAnswer::Between(answer)) = answered.answer else {
            panic!("an answer");
        };
        assert_eq!(answer.passes, expected);
    }
}

fn served(group: &str, plural: &str, name: &str, namespaced: bool) -> ResourceKind {
    let id = ResourceId::of(group, plural);
    ResourceKind {
        id,
        kind: Kind::Resource(id),
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced,
        can_list: true,
        can_watch: true,
        category: KindCategory::Network,
        dedicated_page: false,
    }
}

#[tokio::test(start_paused = true)]
async fn policies_of_another_kind_are_counted_and_not_read() {
    let mut cluster = Cluster::new(vec![storefront(), api()], vec![lets_in(json!([]))]);
    cluster.kinds.kinds = vec![
        served("crd.antrea.io", "networkpolicies", "NetworkPolicy", true),
        served(
            "policy.networking.k8s.io",
            "adminnetworkpolicies",
            "AdminNetworkPolicy",
            false,
        ),
        served(
            "security.istio.io",
            "authorizationpolicies",
            "AuthorizationPolicy",
            true,
        ),
        served(
            "crd.projectcalico.org",
            "networkpolicies",
            "NetworkPolicy",
            true,
        ),
    ];
    let one = |name: &str| json!({"metadata": {"name": name}});
    let list =
        |path: &str, items: Vec<Value>| (path.to_string(), json!({"metadata": {}, "items": items}));
    let antrea = "/apis/crd.antrea.io/v1/namespaces";
    let istio = "/apis/security.istio.io/v1/namespaces";
    let calico = "/apis/crd.projectcalico.org/v1/namespaces";
    cluster.objects = vec![
        list(
            &format!("{antrea}/payments/networkpolicies"),
            vec![one("a"), one("b")],
        ),
        list(&format!("{antrea}/shop/networkpolicies"), Vec::new()),
        list(
            &format!("{istio}/payments/authorizationpolicies"),
            vec![one("a")],
        ),
        list(
            &format!("{istio}/shop/authorizationpolicies"),
            vec![one("a")],
        ),
        list(
            &format!("{istio}/istio-system/authorizationpolicies"),
            vec![one("a")],
        ),
        // The NetworkPolicies of Kubernetes, as Calico shows them.
        list(
            &format!("{calico}/payments/networkpolicies"),
            vec![one("knp.default.api")],
        ),
        list(&format!("{calico}/shop/networkpolicies"), Vec::new()),
    ];
    let admin = "/apis/policy.networking.k8s.io/v1/adminnetworkpolicies".to_string();
    cluster.refused = vec![admin];
    let (answered, server) = cluster.ask(&usual_query()).await;
    assert!(server.unmatched().is_empty());
    let Some(TalkAnswer::Between(answer)) = answered.answer else {
        panic!("an answer");
    };
    let others = |half: &kd_api::talk::TalkHalf| -> Vec<(String, Option<String>, u32)> {
        half.others
            .iter()
            .map(|other| (other.kind.clone(), other.namespace.clone(), other.count))
            .collect()
    };
    let own = Some("payments".to_string());
    // Istio only closes: it changes nothing of what is closed already.
    assert_eq!(
        others(&answer.into),
        [("NetworkPolicy".to_string(), own.clone(), 2)]
    );
    assert_eq!(answer.into.others[0].group, "crd.antrea.io");
    assert!(answer.out.others.is_empty());
    let gaps: Vec<&str> = answered
        .gaps
        .iter()
        .map(|gap| gap.resource.as_str())
        .collect();
    assert_eq!(gaps, ["adminnetworkpolicies.policy.networking.k8s.io"]);

    // What is open can be closed by it, from its own namespace or from the one of Istio.
    cluster.policies.clear();
    let answer = cluster.usual(None).await;
    let istio = "AuthorizationPolicy".to_string();
    assert_eq!(
        others(&answer.into),
        [
            ("NetworkPolicy".to_string(), own.clone(), 2),
            (istio.clone(), Some("istio-system".to_string()), 1),
            (istio, own, 1),
        ],
    );
}

#[tokio::test(start_paused = true)]
async fn another_question_reads_only_what_misses() {
    let cluster = Cluster::new(vec![storefront(), api()], Vec::new());
    let (server, state) = (cluster.server(), cluster.state());
    let first = TalkQuery::Around {
        who: Some(workload("shop", "storefront")),
    };
    let others = OtherKinds::served(&cluster.kinds);
    let mut facts = read(&server, &Wanted::of(&first, &state), &others).await;
    let missing = facts.missing(Wanted::of(&usual_query(), &state));
    facts.absorb(read(&server, &missing, &others).await);
    let policies: Vec<String> = server
        .requests()
        .iter()
        .map(|request| request.path.clone())
        .filter(|path| path.ends_with("networkpolicies"))
        .collect();
    assert_eq!(policies, [policies_path("shop"), policies_path("payments")]);
    assert!(facts.missing(Wanted::of(&usual_query(), &state)).is_empty());
}

#[test]
fn a_port_as_it_is_asked() {
    let port = TalkPort {
        number: 53,
        protocol: TalkProtocol::Udp,
    };
    assert_eq!(TalkPort::parse(&port.to_string()), Some(port));
}
