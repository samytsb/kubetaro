//! From the Pods of a cluster to the rows of the page, with a Prometheus, the autoscalers and
//! the workloads on the fake API server. Every test has a deadline: none waits for real time.

use kd_api::codes::param;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::sizing::{SizedKind, SizingReason, SizingUnreadable, SizingVerdict, WorkloadSizing};
use kd_api::usage::Resource;
use kd_api::usage_history::PrometheusTarget;
use kd_api::{Code, Kind, ObjectKey, UnixMillis};
use serde_json::{Value, json};

use super::query::Asked;
use super::*;
use crate::decode_pod::decode_pod;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use crate::model::{Interner, State};
use crate::usage_history::Unreadable;

/// 14 November 2026, 14:31:01.234 UTC.
const NOW: UnixMillis = 1_794_681_061_234;
const UID: &str = "7b3c1f0e-5a7d-4c1e-9d55-0a4f6b1c2d3e";
const MIB: u64 = 1 << 20;
const QUERY: &str =
    "/api/v1/namespaces/monitoring/services/prometheus-operated:9090/proxy/api/v1/query";
const HORIZONTAL: &str = "/apis/autoscaling/v2/horizontalpodautoscalers";
const VERTICAL: &str = "/apis/autoscaling.k8s.io/v1/verticalpodautoscalers";

fn prometheus() -> PrometheusTarget {
    PrometheusTarget::parse("monitoring/prometheus-operated:9090").expect("a Service")
}

fn container(name: &str, requests: Value, limits: Value) -> Value {
    json!({"name": name, "resources": {"requests": requests, "limits": limits}})
}

/// A Pod of `owner` in `namespace`, with `spec`.
fn pod(namespace: &str, name: &str, owner: (&str, &str), spec: Value) -> Value {
    json!({
        "metadata": {
            "namespace": namespace, "name": name, "uid": UID,
            "creationTimestamp": "2026-11-01T00:00:00Z",
            "labels": {"pod-template-hash": "7d9f8b6c5d"},
            "ownerReferences": [
                {"kind": owner.0, "name": owner.1, "uid": UID, "controller": true}
            ],
        },
        "spec": spec,
        "status": {"phase": "Running"},
    })
}

/// A Pod of the Deployment `name`, with the containers `containers`.
fn of_deployment(namespace: &str, name: &str, end: &str, containers: Vec<Value>) -> Value {
    pod(
        namespace,
        &format!("{name}-7d9f8b6c5d-{end}"),
        ("ReplicaSet", &format!("{name}-7d9f8b6c5d")),
        json!({"containers": containers}),
    )
}

fn state(pods: Vec<Value>) -> State {
    let mut interner = Interner::default();
    let mut state = State::default();
    for pod in pods {
        let pod = decode_pod(&pod.to_string(), &mut interner).expect("a Pod");
        let namespace = pod.meta.namespace.clone().expect("a namespace");
        let key = ObjectKey::namespaced(Kind::Pod, namespace.as_str(), pod.meta.name.as_str());
        state.pods.insert(key, pod);
    }
    state
}

fn held(pods: Vec<Value>) -> Vec<Held> {
    inventory(&state(pods), NOW)
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

/// One number of an answer: the namespace, the label of the workload, the container.
type Line<'a> = (&'a str, &'a str, &'a str, String);

fn vector(lines: &[Line<'_>]) -> FakeResponse {
    let result: Vec<Value> = lines
        .iter()
        .map(|(namespace, owner, container, value)| {
            json!({"metric": {"namespace": namespace, "owner": owner, "container": container},
                   "value": [1_794_681_000, value]})
        })
        .collect();
    let body = json!({"status": "success", "data": {"resultType": "vector", "result": result}});
    FakeResponse::json(200, &body.to_string())
}

/// What a container used: its labels, thousandths of a core, MiB and hours seen.
type Seen<'a> = (&'a str, &'a str, &'a str, u32, u32, u32);

/// The three queries about `namespaces` are answered with `seen`.
fn measured(server: &FakeApiServer, namespaces: &[&str], seen: &[Seen<'_>]) {
    let namespaces = names(namespaces);
    for asked in Asked::ALL {
        let lines: Vec<Line<'_>> = seen
            .iter()
            .map(|(namespace, owner, container, cpu, memory, hours)| {
                let value = match asked {
                    Asked::Peak => (u64::from(*memory) * MIB).to_string(),
                    Asked::Hours => hours.to_string(),
                    Asked::Cpu => format!("{}", f64::from(*cpu) / 1_000.0),
                };
                (*namespace, *owner, *container, value)
            })
            .collect();
        server.on(
            RouteMatch::get(QUERY).query("query", &asked.query(&namespaces)),
            vector(&lines),
        );
    }
}

async fn read(server: &FakeApiServer, namespaces: &[&str]) -> Result<Measures, Unreadable> {
    read_group(server, &prometheus(), &names(namespaces), NOW).await
}

/// The rows of `pods`, all of the namespace `shop`, whose containers used `seen`.
async fn rows(pods: Vec<Value>, scalers: &Scalers, seen: &[Seen<'_>]) -> Vec<WorkloadSizing> {
    let server = FakeApiServer::new();
    measured(&server, &["shop"], seen);
    let measures = read(&server, &["shop"]).await.expect("three answers");
    weigh(
        &held(pods),
        &measures,
        scalers,
        Some((192_000, 768 * 1_024)),
    )
}

fn row<'r>(rows: &'r [WorkloadSizing], name: &str) -> &'r WorkloadSizing {
    rows.iter()
        .find(|row| row.key.name == name)
        .unwrap_or_else(|| panic!("no {name} in {rows:#?}"))
}

fn catalog(end: &str) -> Value {
    of_deployment(
        "shop",
        "catalog",
        end,
        vec![
            container(
                "api",
                json!({"cpu": "1", "memory": "2Gi"}),
                json!({"cpu": "2", "memory": "3Gi"}),
            ),
            container(
                "istio-proxy",
                json!({"cpu": "100m", "memory": "128Mi"}),
                json!({"cpu": "2", "memory": "1Gi"}),
            ),
        ],
    )
}

const CATALOG: [Seen<'static>; 2] = [
    ("shop", "r/catalog", "api", 165, 610, 168),
    ("shop", "r/catalog", "istio-proxy", 18, 74, 168),
];

#[tokio::test(start_paused = true)]
async fn a_workload_adds_up_its_containers_and_all_its_pods() {
    let pods = vec![catalog("aaaaa"), catalog("bbbbb"), catalog("ccccc")];
    let rows = rows(pods, &Scalers::default(), &CATALOG).await;
    let [row] = rows.as_slice() else {
        panic!("one Deployment: {rows:?}");
    };
    assert_eq!((row.kind, row.pods), (SizedKind::Deployment, 3));
    assert_eq!(
        row.key.kind,
        Kind::Resource(ResourceId::of("apps", "deployments"))
    );
    assert_eq!(row.verdict, SizingVerdict::Lower);
    // One Pod.
    assert_eq!(row.cpu.used, Some(183));
    assert_eq!(row.cpu.request, Some(1_100));
    assert_eq!(row.cpu.limit, Some(4_000));
    assert_eq!(row.memory.used, Some(684));
    // 200m and 20m; 768 Mi and 96 Mi.
    assert_eq!(row.cpu.new_request, Some(220));
    assert_eq!(row.memory.new_request, Some(768 + 96));
    // The three of them.
    assert_eq!(row.spare_cpu, 3 * (1_100 - 220));
    assert_eq!(row.spare_memory, 3 * (2_176 - 864));
    assert!(row.reasons().is_empty());
}

/// What a real Prometheus answers for a container that uses 20 thousandths of a core all the
/// time: a rate is a division, and its last digits are noise.
#[tokio::test(start_paused = true)]
async fn the_noise_of_a_rate_is_not_one_thousandth_more() {
    let pods = || {
        let asked = json!({"cpu": "500m", "memory": "512Mi"});
        vec![of_deployment(
            "shop",
            "web",
            "aaaaa",
            vec![container("web", asked, json!({}))],
        )]
    };
    for (rate, used, proposed) in [("0.02000000000000455", 20, 20), ("0.0201", 21, 25)] {
        let server = FakeApiServer::new();
        for asked in Asked::ALL {
            let value = match asked {
                Asked::Peak => (100 * MIB).to_string(),
                Asked::Hours => "168".to_string(),
                Asked::Cpu => rate.to_string(),
            };
            server.on(
                RouteMatch::get(QUERY).query("query", &asked.query(&names(&["shop"]))),
                vector(&[("shop", "r/web", "web", value)]),
            );
        }
        let measures = read(&server, &["shop"]).await.expect("three answers");
        let rows = weigh(&held(pods()), &measures, &Scalers::default(), None);
        let cpu = row(&rows, "web").cpu;
        assert_eq!(
            (cpu.used, cpu.new_request),
            (Some(used), Some(proposed)),
            "{rate}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_queries_go_through_the_api_server_one_after_the_other() {
    let server = FakeApiServer::new();
    measured(&server, &["shop", "web"], &CATALOG);
    let measures = read(&server, &["shop", "web"]).await.expect("read");
    assert!(measures.has("shop") && measures.has("web"));
    assert!(!measures.has("data"));
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    assert!(server.unmatched().is_empty());
    for request in &requests {
        assert_eq!(request.method, http::Method::GET);
        assert_eq!(request.path, QUERY);
        // On five whole minutes.
        assert_eq!(request.query_value("time").as_deref(), Some("1794681000"));
        assert_eq!(request.query_value("timeout").as_deref(), Some("15s"));
        // No name of a workload leaves in a query.
        let query = request.query_value("query").expect("a query");
        assert!(!query.contains("catalog") && !query.contains("istio"));
    }
}

#[test]
fn an_address_stays_short_enough_for_the_largest_group() {
    let namespaces: Vec<String> = (0..60)
        .map(|index| format!("{}-{index:02}", "n".repeat(60)))
        .collect();
    let pods = namespaces
        .iter()
        .map(|name| of_deployment(name, "web", "aaaaa", vec![json!({"name": "app"})]))
        .collect();
    let groups = groups(&held(pods), |_| true);
    assert_eq!(groups.iter().flatten().count(), 60);
    for group in groups {
        for asked in Asked::ALL {
            let request =
                crate::usage_history::instant_request(&prometheus(), &asked.query(&group), NOW)
                    .expect("a request");
            // Most servers and proxies refuse a line past 8 KiB.
            assert!(request.uri().to_string().len() < 7_000);
        }
    }
}

#[test]
fn a_group_holds_300_containers_and_the_largest_reserve_first() {
    let web = |namespace: &str, count: usize, cpu: &str| -> Vec<Value> {
        (0..count)
            .map(|index| {
                let end = format!("{index:05}");
                let app = container("app", json!({"cpu": cpu}), json!({}));
                of_deployment(namespace, "web", &end, vec![app])
            })
            .collect()
    };
    let mut pods = web("small", 10, "10m");
    pods.extend(web("large", 301, "20m"));
    pods.extend(web("costly", 200, "2"));
    pods.extend(web("other", 95, "100m"));
    let held = held(pods);
    assert_eq!(
        groups(&held, |_| true),
        [
            // 200 and 95 containers, then ten more would be too many.
            names(&["costly", "other"]),
            // One that is too large is alone.
            names(&["large"]),
            names(&["small"]),
        ]
    );
    assert_eq!(groups(&held, |name| name == "small"), [names(&["small"])]);
    assert!(groups(&held, |_| false).is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_init_container_counts_for_what_the_pod_reserves_and_nothing_else() {
    let app = container("app", json!({"cpu": "1", "memory": "1Gi"}), json!({}));
    let mut mesh = container("mesh", json!({"cpu": "500m", "memory": "256Mi"}), json!({}));
    mesh["restartPolicy"] = json!("Always");
    let migrate = container(
        "migrate",
        json!({"cpu": "800m", "memory": "64Mi"}),
        json!({}),
    );
    let spec = json!({"initContainers": [migrate, mesh], "containers": [app]});
    let pods = vec![pod("shop", "db-0", ("StatefulSet", "db"), spec)];
    let seen = [
        ("shop", "s/db", "app", 81, 300, 168),
        ("shop", "s/db", "mesh", 40, 50, 168),
        // A Prometheus has it too, for the minute it ran.
        ("shop", "s/db", "migrate", 790, 60, 1),
    ];
    let rows = rows(pods, &Scalers::default(), &seen).await;
    let db = row(&rows, "db");
    let shown: Vec<&str> = db.containers.iter().map(|own| own.name.as_str()).collect();
    assert_eq!(shown, ["mesh", "app"]);
    assert_eq!(db.cpu.request, Some(1_500));
    assert_eq!(db.cpu.new_request, Some(140));
    // The init container still asks for 800m, which the Pod reserves as it starts.
    assert_eq!(db.spare_cpu, 1_500 - 800);
    // 384 and 64 Mi: more than it needs to start.
    assert_eq!(db.spare_memory, 1_280 - 448);
}

#[tokio::test(start_paused = true)]
async fn what_may_run_short_comes_first_with_the_worst_reason() {
    let one = |name: &str, requests: Value, limits: Value| {
        of_deployment(
            "shop",
            name,
            "aaaaa",
            vec![container("app", requests, limits)],
        )
    };
    let asked = json!({"cpu": "500m", "memory": "512Mi"});
    let mut killed = one("killed", asked.clone(), json!({"memory": "768Mi"}));
    killed["status"]["containerStatuses"] = json!([{
        "name": "app", "restartCount": 3, "ready": true, "state": {"running": {}},
        "lastState": {"terminated": {
            "reason": "OOMKilled", "exitCode": 137, "finishedAt": "2026-11-12T22:14:00Z",
        }},
    }]);
    let mut killed_long_ago = killed.clone();
    killed_long_ago["metadata"]["name"] = json!("fine-7d9f8b6c5d-aaaaa");
    killed_long_ago["metadata"]["ownerReferences"][0]["name"] = json!("fine-7d9f8b6c5d");
    killed_long_ago["status"]["containerStatuses"][0]["lastState"]["terminated"]["finishedAt"] =
        json!("2026-11-02T00:00:00Z");
    let pods = vec![
        one("bare", json!({}), json!({})),
        one("near", asked.clone(), json!({"memory": "1Gi"})),
        one("over", asked.clone(), json!({})),
        one("spare", json!({"cpu": "2", "memory": "1Gi"}), json!({})),
        one("small", json!({"cpu": "100m", "memory": "64Mi"}), json!({})),
        killed_long_ago,
        killed,
    ];
    let seen = [
        ("shop", "r/bare", "app", 100, 100, 168),
        ("shop", "r/near", "app", 480, 1_000, 168),
        ("shop", "r/over", "app", 480, 600, 168),
        ("shop", "r/spare", "app", 100, 800, 168),
        ("shop", "r/small", "app", 70, 30, 168),
        ("shop", "r/fine", "app", 400, 400, 168),
        ("shop", "r/killed", "app", 480, 400, 168),
    ];
    let rows = rows(pods, &Scalers::default(), &seen).await;
    let order: Vec<&str> = rows.iter().map(|row| row.key.name.as_str()).collect();
    assert_eq!(
        order,
        ["killed", "near", "over", "bare", "spare", "fine", "small"]
    );
    let worst = |name: &str| {
        row(&rows, name)
            .reasons()
            .first()
            .map(|(reason, _)| *reason)
    };
    assert_eq!(worst("killed"), Some(SizingReason::OutOfMemory));
    assert_eq!(worst("near"), Some(SizingReason::MemoryNearLimit));
    assert_eq!(worst("over"), Some(SizingReason::MemoryOverRequest));
    assert_eq!(worst("bare"), Some(SizingReason::NoMemoryRequest));
    for name in ["spare", "fine", "small"] {
        assert_eq!(worst(name), None, "{name}");
    }
    let killed = &row(&rows, "killed").containers[0];
    assert_eq!(killed.killed_at, Some(1_794_521_640_000));
    assert_eq!(killed.memory.new_request, Some(1_024));
    // 100m to 80m would give 20m back: not worth a change, and none is proposed.
    let small = row(&rows, "small");
    assert_eq!(small.verdict, SizingVerdict::Fine);
    assert!(!small.changes());
    assert_eq!((small.spare_cpu, small.spare_memory), (0, 0));
}

#[tokio::test(start_paused = true)]
async fn less_than_five_days_proposes_nothing_but_says_what_is_about_to_break() {
    let one = |name: &str| {
        let app = container(
            "app",
            json!({"cpu": "1", "memory": "512Mi"}),
            json!({"memory": "1Gi"}),
        );
        of_deployment("shop", name, "aaaaa", vec![app])
    };
    let seen = [
        ("shop", "r/new", "app", 50, 100, 119),
        ("shop", "r/tight", "app", 50, 1_000, 30),
        ("shop", "r/enough", "app", 50, 100, 120),
        ("shop", "r/minutes", "app", 1, 4, 0),
    ];
    let names = ["new", "tight", "enough", "minutes", "unknown"];
    let pods = names.map(one).into();
    let rows = rows(pods, &Scalers::default(), &seen).await;
    let new = row(&rows, "new");
    assert_eq!((new.verdict, new.hours()), (SizingVerdict::Unseen, 119));
    assert_eq!(new.memory.used, Some(100), "what was seen is shown");
    assert!(!new.changes());
    let tight = row(&rows, "tight");
    assert_eq!(tight.verdict, SizingVerdict::Raise);
    assert!(!tight.changes());
    assert_eq!(row(&rows, "enough").verdict, SizingVerdict::Lower);
    // Started a moment ago: it has numbers, so it was seen.
    let minutes = row(&rows, "minutes");
    assert_eq!(
        (minutes.verdict, minutes.hours()),
        (SizingVerdict::Unseen, 1)
    );
    assert_eq!(minutes.cpu.used, Some(1));
    let unknown = row(&rows, "unknown");
    assert_eq!(
        (unknown.verdict, unknown.hours()),
        (SizingVerdict::Unseen, 0)
    );
}

#[test]
fn only_the_pods_of_a_deployment_a_statefulset_or_a_daemonset_count() {
    let spec = || json!({"containers": [{"name": "app"}]});
    let mut done = of_deployment("shop", "web", "bbbbb", vec![json!({"name": "app"})]);
    done["status"]["phase"] = json!("Succeeded");
    let mut bare = pod("shop", "debug", ("Job", "x"), spec());
    bare["metadata"]["ownerReferences"] = json!([]);
    let mut rollout = pod(
        "shop",
        "canary-5f7c4bbbbb-aaaaa",
        ("ReplicaSet", "canary-5f7c4bbbbb"),
        spec(),
    );
    rollout["metadata"]["labels"] = json!({"rollouts-pod-template-hash": "5f7c4bbbbb"});
    let held = held(vec![
        of_deployment("shop", "web", "aaaaa", vec![json!({"name": "app"})]),
        done,
        bare,
        rollout,
        pod(
            "shop",
            "backup-29512345-x7k2p",
            ("Job", "backup-29512345"),
            spec(),
        ),
        pod("kube-system", "agent-x7k2p", ("DaemonSet", "agent"), spec()),
        pod("kube-system", "agent-x7k2q", ("DaemonSet", "agent"), spec()),
        pod("shop", "db-0", ("StatefulSet", "db"), spec()),
    ]);
    let found: Vec<_> = held
        .iter()
        .map(|held| (held.kind, held.name.as_str(), held.pods))
        .collect();
    assert_eq!(
        found,
        [
            (SizedKind::DaemonSet, "agent", 2),
            (SizedKind::Deployment, "web", 1),
            (SizedKind::StatefulSet, "db", 1),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn two_workloads_that_look_the_same_have_no_numbers() {
    // Both have a name cut at 47 letters: a Prometheus cannot tell their Pods apart.
    let start = "a".repeat(47);
    let long = |last: &str| {
        let app = container("app", json!({"cpu": "2"}), json!({}));
        let end = "7d9f8b6c5dx7k2p4";
        assert_eq!(end.len(), 16);
        let mut pod = of_deployment("shop", &format!("{start}{last}"), "x", vec![app]);
        // The Pods of the two never have the same name.
        pod["metadata"]["name"] = json!(format!("{start}{}{last}", &end[..15]));
        pod
    };
    let label = format!("l/{start}");
    let seen = [("shop", label.as_str(), "app", 100, 100, 168)];
    let alone = rows(vec![long("b")], &Scalers::default(), &seen).await;
    assert_eq!(alone[0].cpu.used, Some(100));
    let both = rows(vec![long("b"), long("c")], &Scalers::default(), &seen).await;
    assert_eq!(both.len(), 2);
    for row in both {
        assert_eq!((row.verdict, row.cpu.used), (SizingVerdict::Unseen, None));
    }
}

fn kinds(vertical: bool) -> KindList {
    let of = |group: &str, plural: &str, version: &str| ResourceKind {
        id: ResourceId::of(group, plural),
        kind: Kind::Resource(ResourceId::of(group, plural)),
        name: plural.to_string(),
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Config,
        dedicated_page: false,
    };
    let mut kinds = vec![of("autoscaling", "horizontalpodautoscalers", "v2")];
    if vertical {
        kinds.push(of("autoscaling.k8s.io", "verticalpodautoscalers", "v1"));
    }
    KindList {
        kinds,
        ..KindList::default()
    }
}

fn horizontal(name: &str, target: &str, metrics: Value) -> Value {
    json!({"metadata": {"namespace": "shop", "name": name}, "spec": {
        "scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": target},
        "maxReplicas": 10, "metrics": metrics,
    }})
}

fn utilization(resource: &str, percent: u32) -> Value {
    json!({"type": "Resource", "resource": {
        "name": resource, "target": {"type": "Utilization", "averageUtilization": percent},
    }})
}

fn list(items: Vec<Value>, next: &str) -> FakeResponse {
    let body = json!({"kind": "List", "metadata": {"continue": next}, "items": items});
    FakeResponse::json(200, &body.to_string())
}

#[tokio::test(start_paused = true)]
async fn an_autoscaler_on_a_percentage_is_taken_into_account() {
    let server = FakeApiServer::new();
    let value = json!({"type": "Resource", "resource": {
        "name": "cpu", "target": {"type": "AverageValue", "averageValue": "500m"},
    }});
    let external = json!({"type": "External", "external": {"metric": {"name": "queue"}}});
    server.on(
        RouteMatch::get(HORIZONTAL).query("continue", "more"),
        list(
            vec![horizontal("quiet", "quiet", json!([value, external]))],
            "",
        ),
    );
    server.on(
        RouteMatch::get(HORIZONTAL),
        list(
            vec![horizontal(
                "web-hpa",
                "web",
                json!([utilization("cpu", 70)]),
            )],
            "more",
        ),
    );
    let scalers = read_scalers(&server, &ScalerVersions::served(&kinds(false))).await;
    assert!(scalers.gaps.is_empty());
    assert_eq!(server.requests().len(), 2, "no list of what is not served");

    let one = |name: &str| {
        let app = container("app", json!({"cpu": "800m"}), json!({}));
        of_deployment("shop", name, "aaaaa", vec![app])
    };
    let seen = [
        ("shop", "r/web", "app", 212, 10, 168),
        ("shop", "r/quiet", "app", 212, 10, 168),
    ];
    let rows = rows(vec![one("web"), one("quiet")], &scalers, &seen).await;
    let web = row(&rows, "web");
    // 212 / 70 % = 303.
    assert_eq!(web.cpu.new_request, Some(400));
    let [scaler] = web.scalers.as_slice() else {
        panic!("one metric: {:?}", web.scalers);
    };
    assert_eq!((scaler.name.as_str(), scaler.percent), ("web-hpa", 70));
    assert_eq!(scaler.resource, Resource::Cpu);
    assert_eq!((scaler.from, scaler.after), (Some(560), Some(280)));
    let quiet = row(&rows, "quiet");
    assert_eq!(quiet.cpu.new_request, Some(250));
    assert!(quiet.scalers.is_empty(), "it looks at no request");
}

#[tokio::test(start_paused = true)]
async fn nothing_is_proposed_to_what_a_vertical_autoscaler_looks_after() {
    let server = FakeApiServer::new();
    server.on(RouteMatch::get(HORIZONTAL), list(Vec::new(), ""));
    let vertical = json!({"metadata": {"namespace": "shop", "name": "catalog-vpa"}, "spec": {
        "targetRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "catalog"},
        "updatePolicy": {"updateMode": "Off"},
    }});
    server.on(RouteMatch::get(VERTICAL), list(vec![vertical], ""));
    let scalers = read_scalers(&server, &ScalerVersions::served(&kinds(true))).await;
    let rows = rows(vec![catalog("aaaaa")], &scalers, &CATALOG).await;
    assert_eq!(rows[0].verdict, SizingVerdict::Autoscaled);
    assert_eq!(rows[0].vertical.as_deref(), Some("catalog-vpa"));
    assert!(!rows[0].changes());
    assert_eq!((rows[0].spare_cpu, rows[0].spare_memory), (0, 0));
}

#[tokio::test(start_paused = true)]
async fn a_list_that_is_refused_is_a_gap_and_the_other_one_counts() {
    let server = FakeApiServer::new();
    server.on(
        RouteMatch::get(HORIZONTAL),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    server.on(RouteMatch::get(VERTICAL), FakeResponse::hang());
    let scalers = read_scalers(&server, &ScalerVersions::served(&kinds(true))).await;
    let gaps: Vec<(Code, &str)> = scalers
        .gaps
        .iter()
        .map(|gap| (gap.code, gap.params[param::KIND].as_str()))
        .collect();
    assert_eq!(
        gaps,
        [
            (Code::AccessForbidden, "HorizontalPodAutoscalers"),
            (Code::AccessTimeout, "VerticalPodAutoscalers"),
        ]
    );
    // Nothing is asked twice.
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn pods_that_would_lose_their_class_say_so() {
    let equal = json!({"cpu": "2", "memory": "2Gi"});
    let app = container("app", equal.clone(), equal.clone());
    let pods = vec![
        of_deployment("shop", "exact", "aaaaa", vec![app]),
        catalog("aaaaa"),
    ];
    let seen = [
        ("shop", "r/exact", "app", 100, 100, 168),
        CATALOG[0],
        CATALOG[1],
    ];
    let rows = rows(pods, &Scalers::default(), &seen).await;
    assert!(row(&rows, "exact").loses_guaranteed);
    assert!(!row(&rows, "catalog").loses_guaranteed);
}

async fn refused(response: FakeResponse) -> Unreadable {
    let server = FakeApiServer::new();
    server.always(RouteMatch::get(QUERY), response);
    let refused = read(&server, &["shop"]).await.expect_err("no number");
    assert_eq!(
        server.requests().len(),
        1,
        "no heavier query after a failure"
    );
    assert_eq!(
        refused.params[param::NAME],
        "monitoring/prometheus-operated:9090"
    );
    refused
}

#[tokio::test(start_paused = true)]
async fn a_failure_says_why_and_whether_another_group_may_be_asked() {
    let too_many = r#"{"status":"error","errorType":"execution","error":"query processing would load too many samples into memory in query execution"}"#;
    let large = "x".repeat(MAX_ANSWER_BYTES + 1);
    for (response, code, goes_on) in [
        (
            FakeResponse::json(422, too_many),
            Code::UsageHistoryQueryFailed,
            true,
        ),
        (FakeResponse::hang(), Code::UsageHistoryTimeout, true),
        (
            FakeResponse::json(200, &large),
            Code::UsageHistoryTooLarge,
            true,
        ),
        (
            FakeResponse::kube_status(403, "Forbidden", "services is forbidden"),
            Code::UsageHistoryForbidden,
            false,
        ),
        (
            FakeResponse::kube_status(404, "NotFound", "services not found"),
            Code::UsageHistoryNotFound,
            false,
        ),
        (
            FakeResponse::kube_status(503, "ServiceUnavailable", "no endpoints available"),
            Code::UsageHistoryUnreachable,
            false,
        ),
        (
            FakeResponse::json(200, "<html>Grafana</html>"),
            Code::UsageHistoryNotPrometheus,
            false,
        ),
    ] {
        let refused = refused(response).await;
        assert_eq!(refused.code, code);
        assert_eq!(is_about_the_group(code), goes_on, "{code:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_numbers_of_several_clusters_are_refused() {
    let server = FakeApiServer::new();
    let body = json!({"status": "success", "data": {"resultType": "vector", "result": [
        {"metric": {"cluster": "a", "namespace": "shop", "owner": "r/web"}, "value": [1, "1"]},
        {"metric": {"cluster": "b", "namespace": "shop", "owner": "r/web"}, "value": [1, "2"]},
    ]}});
    server.always(
        RouteMatch::get(QUERY),
        FakeResponse::json(200, &body.to_string()),
    );
    let refused = read(&server, &["shop"]).await.expect_err("two clusters");
    assert_eq!(refused.code, Code::UsageHistorySeveralClusters);
    assert!(!is_about_the_group(refused.code));
}

fn catalog_key() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", "deployments")),
        "shop",
        "catalog",
    )
}

#[tokio::test(start_paused = true)]
async fn the_yaml_keeps_what_the_workload_asks_for_beside_them() {
    let server = FakeApiServer::new();
    let workload = json!({
        "kind": "Deployment",
        "metadata": {"name": "catalog", "namespace": "shop",
            "annotations": {"argocd.argoproj.io/tracking-id": "shop:apps/Deployment:shop/catalog"}},
        "spec": {"template": {"spec": {"containers": [
            {"name": "api", "resources": {
                "requests": {"cpu": "1", "memory": "2Gi", "nvidia.com/gpu": "1"},
                "limits": {"cpu": "2", "memory": "3Gi", "nvidia.com/gpu": "1"},
                "claims": [{"name": "gpu"}],
            }},
        ]}}},
    });
    server.on(
        RouteMatch::get("/apis/apps/v1/namespaces/shop/deployments/catalog"),
        FakeResponse::json(200, &workload.to_string()),
    );
    let rows = rows(vec![catalog("aaaaa")], &Scalers::default(), &CATALOG).await;
    let row = &rows[0];
    let waiting = open_row(row, None);
    assert!(waiting.reading && waiting.yaml.is_empty());

    let template = read_template(&server, SizedKind::Deployment, &catalog_key()).await;
    let open = open_row(row, Some(&template));
    let text: Vec<&str> = open.yaml.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        text.join("\n"),
        r#"containers:
  - name: api
    resources:
      requests:
        cpu: 200m
        memory: 768Mi
        nvidia.com/gpu: "1"
      limits:
        cpu: "2"
        memory: 3Gi
        nvidia.com/gpu: "1"
      claims:
        - name: gpu"#
    );
    let changed: Vec<&str> = open
        .yaml
        .iter()
        .filter(|line| line.changed)
        .map(|line| line.text.trim())
        .collect();
    assert_eq!(changed, ["cpu: 200m", "memory: 768Mi"]);
    assert_eq!(open.added, ["istio-proxy"], "added as the Pods were made");
    assert!(open.argo_cd && !open.reading);
    assert_eq!(open.failed, None);
}

#[tokio::test(start_paused = true)]
async fn a_workload_that_cannot_be_read_has_no_yaml() {
    let rows = rows(vec![catalog("aaaaa")], &Scalers::default(), &CATALOG).await;
    for (response, why) in [
        (
            FakeResponse::kube_status(403, "Forbidden", "no"),
            SizingUnreadable::Forbidden,
        ),
        (
            FakeResponse::kube_status(404, "NotFound", "no"),
            SizingUnreadable::Gone,
        ),
        (FakeResponse::hang(), SizingUnreadable::Failed),
    ] {
        let server = FakeApiServer::new();
        server.always(
            RouteMatch::get("/apis/apps/v1/namespaces/shop/deployments/catalog"),
            response,
        );
        let read = read_template(&server, SizedKind::Deployment, &catalog_key()).await;
        let open = open_row(&rows[0], Some(&read));
        assert_eq!(open.failed, Some(why));
        assert!(open.yaml.is_empty() && !open.reading);
    }
}
