//! The reads over the fake server, and the answer for a target.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::*;
use crate::decode_meta::METADATA_MEDIA_TYPE;
use crate::live::TransportError;
use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

const FLOW: &str = "/apis/flowcontrol.apiserver.k8s.io/v1";
const ADMISSION: &str = "/apis/admissionregistration.k8s.io/v1";

/// Every list of the page but the ones of the APIs that leave.
const LISTS: [&str; 9] = [
    "/api/v1/nodes",
    "/api/v1/pods",
    "/api/v1/persistentvolumes",
    "/api/v1/secrets",
    "/apis/policy/v1/poddisruptionbudgets",
    "/apis/apps/v1/deployments",
    "/apis/apps/v1/statefulsets",
    "/apis/admissionregistration.k8s.io/v1/validatingwebhookconfigurations",
    "/apis/admissionregistration.k8s.io/v1/mutatingwebhookconfigurations",
];

fn page(kind: &str, items: &Value) -> FakeResponse {
    let body = json!({"kind": kind, "metadata": {}, "items": items});
    FakeResponse::json(200, &body.to_string())
}

fn heads(items: &Value) -> FakeResponse {
    page("PartialObjectMetadataList", items)
}

fn refused() -> FakeResponse {
    FakeResponse::kube_status(403, "Forbidden", "no")
}

/// The discovery of a cluster that serves these `(group, version, plural)`.
fn discovery(served: &[(&str, &str, &str)]) -> FakeResponse {
    let items: Vec<Value> = served
        .iter()
        .map(|(group, version, plural)| {
            json!({"metadata": {"name": group}, "versions": [{"version": version, "resources": [{
                "resource": plural, "scope": "Cluster", "verbs": ["list"],
                "responseKind": {"kind": "Any"},
            }]}]})
        })
        .collect();
    let body = json!({"kind": "APIGroupDiscoveryList", "items": items});
    FakeResponse::json(200, &body.to_string())
}

const FLOW_GROUP: &str = "flowcontrol.apiserver.k8s.io";

/// A cluster in 1.31 that serves both versions of the FlowSchemas, but for `answers`.
fn cluster(answers: Vec<(&str, FakeResponse)>) -> FakeApiServer {
    let server = FakeApiServer::new();
    answer_with(&server, answers);
    server
}

fn answer_with(server: &FakeApiServer, answers: Vec<(&str, FakeResponse)>) {
    let schemas = format!("{FLOW}/flowschemas");
    let mut usual = vec![
        (
            "/version",
            FakeResponse::json(
                200,
                r#"{"major":"1","minor":"31","gitVersion":"v1.31.4-eks-7f9249a"}"#,
            ),
        ),
        (
            "/apis",
            discovery(&[
                (FLOW_GROUP, "v1", "flowschemas"),
                (FLOW_GROUP, "v1beta3", "flowschemas"),
            ]),
        ),
        (schemas.as_str(), heads(&json!([]))),
    ];
    usual.extend(LISTS.map(|path| {
        let empty = json!([]);
        let answer = if path.ends_with("secrets") {
            heads(&empty)
        } else {
            page("List", &empty)
        };
        (path, answer)
    }));
    // `always` replaces the answer of a route.
    for (path, answer) in usual.into_iter().chain(answers) {
        server.always(RouteMatch::get(path), answer);
    }
}

fn known(reading: &Reading) -> Known<'_> {
    Known {
        reading,
        calls: None,
        reading_calls: false,
        manifests: None,
        reading_manifests: false,
    }
}

fn answer_of(reading: &Reading, target: Option<u32>) -> UpgradeAnswer {
    answer(known(reading), target.map(Minor)).expect("the version is known")
}

fn names(list: &ObjectList) -> Vec<&str> {
    list.objects.iter().map(|key| key.name.as_str()).collect()
}

fn node(name: &str, version: &str) -> Value {
    json!({"metadata": {"name": name}, "status": {"nodeInfo": {"kubeletVersion": version}}})
}

// ---------------------------------------------------------------- the reads

#[tokio::test(start_paused = true)]
async fn one_bounded_read_of_each_list_and_no_secret_in_full() {
    let server = cluster(Vec::new());
    let reading = read(&server).await;
    assert_eq!(reading.missing, []);
    assert!(server.unmatched().is_empty(), "{:?}", server.unmatched());
    // The version, the discovery, the lists, the FlowSchemas.
    assert_eq!(server.requests().len(), 2 + LISTS.len() + 1);
    for request in server.requests() {
        assert_eq!(request.method, http::Method::GET);
        assert_eq!(request.query_value("watch"), None);
        if request.path != "/version" && request.path != "/apis" {
            assert_eq!(request.query_value("limit").as_deref(), Some("500"));
        }
        // The version that leaves is not asked for: it would count as a call.
        assert!(!request.path.contains("v1beta3"), "{}", request.path);
        if request.path.contains("secrets") {
            assert!(
                request
                    .accept()
                    .is_some_and(|accept| accept.contains("PartialObjectMetadataList")),
            );
            assert_eq!(
                request.query_value("labelSelector").as_deref(),
                Some("owner=helm,status notin (superseded,uninstalled,uninstalling)"),
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_whole_secret_is_refused_before_it_is_read() {
    let server = cluster(vec![(
        "/api/v1/secrets",
        page(
            "SecretList",
            &json!([{"metadata": {"name": "s"}, "data": {"k": "dg=="}}]),
        ),
    )]);
    let reading = read(&server).await;
    assert_eq!(
        reading.missing,
        [Missing::of(UpgradeRead::Releases, GapWhy::Failed)],
    );
}

#[tokio::test(start_paused = true)]
async fn each_refusal_is_one_check_less() {
    for (path, missing) in [
        ("/api/v1/nodes", UpgradeRead::Nodes),
        ("/api/v1/pods", UpgradeRead::Pods),
        ("/api/v1/persistentvolumes", UpgradeRead::Volumes),
        ("/api/v1/secrets", UpgradeRead::Releases),
        ("/apis", UpgradeRead::Served),
        ("/apis/policy/v1/poddisruptionbudgets", UpgradeRead::Budgets),
        ("/apis/apps/v1/statefulsets", UpgradeRead::Workloads),
        (
            "/apis/admissionregistration.k8s.io/v1/validatingwebhookconfigurations",
            UpgradeRead::Webhooks,
        ),
        (
            "/apis/flowcontrol.apiserver.k8s.io/v1/flowschemas",
            UpgradeRead::Objects {
                kind: "FlowSchema".to_string(),
            },
        ),
    ] {
        let server = cluster(vec![(path, refused())]);
        let reading = read(&server).await;
        let [found] = reading.missing.as_slice() else {
            panic!("one check less: {:?}", reading.missing);
        };
        assert_eq!((&found.read, found.why), (&missing, GapWhy::Forbidden));
        // The rest of the page stays.
        assert_eq!(answer_of(&reading, None).target, Minor(32));
    }
}

#[tokio::test(start_paused = true)]
async fn the_command_of_a_refusal_names_the_list_that_was_refused() {
    let admission = |plural: &str| format!("{plural}.admissionregistration.k8s.io");
    for (path, right) in [
        ("/apis/apps/v1/deployments", "deployments.apps".to_string()),
        (
            "/apis/apps/v1/statefulsets",
            "statefulsets.apps".to_string(),
        ),
        (
            "/apis/admissionregistration.k8s.io/v1/validatingwebhookconfigurations",
            admission("validatingwebhookconfigurations"),
        ),
        (
            "/apis/admissionregistration.k8s.io/v1/mutatingwebhookconfigurations",
            admission("mutatingwebhookconfigurations"),
        ),
    ] {
        let reading = read(&cluster(vec![(path, refused())])).await;
        let [missing] = reading.missing.as_slice() else {
            panic!("one refusal: {:?}", reading.missing);
        };
        assert_eq!(
            gap(missing, "prod", None).command,
            Some(format!(
                "kubectl auth can-i list {right} --all-namespaces --context=prod"
            )),
        );
    }
}

#[tokio::test(start_paused = true)]
async fn two_refusals_of_one_check_are_said_once() {
    let server = cluster(vec![
        ("/apis/apps/v1/deployments", refused()),
        ("/apis/apps/v1/statefulsets", refused()),
        (
            "/apis/admissionregistration.k8s.io/v1/validatingwebhookconfigurations",
            refused(),
        ),
        (
            "/apis/admissionregistration.k8s.io/v1/mutatingwebhookconfigurations",
            refused(),
        ),
    ]);
    let reading = read(&server).await;
    let said: Vec<_> = reading.missing.iter().map(|own| &own.read).collect();
    assert_eq!(said, [&UpgradeRead::Workloads, &UpgradeRead::Webhooks]);
}

/// Of two reasons, the one the user can do something about.
#[tokio::test(start_paused = true)]
async fn a_refusal_is_said_before_another_reason() {
    let server = cluster(vec![
        (
            "/apis/apps/v1/deployments",
            FakeResponse::json(200, "not a list"),
        ),
        ("/apis/apps/v1/statefulsets", refused()),
    ]);
    let reading = read(&server).await;
    let [missing] = reading.missing.as_slice() else {
        panic!("one check: {:?}", reading.missing);
    };
    assert_eq!(
        gap(missing, "prod", None).command.as_deref(),
        Some("kubectl auth can-i list statefulsets.apps --all-namespaces --context=prod"),
    );
}

#[tokio::test(start_paused = true)]
async fn a_kind_that_was_not_read_is_said_once() {
    let plural = "horizontalpodautoscalers";
    // Two of its versions leave on the way: 1.25 and 1.26.
    let versions = ["v2", "v2beta1", "v2beta2"].map(|version| ("autoscaling", version, plural));
    let server = cluster(vec![
        (
            "/version",
            FakeResponse::json(200, r#"{"gitVersion":"v1.24.17"}"#),
        ),
        ("/apis", discovery(&versions)),
        ("/apis/autoscaling/v2/horizontalpodautoscalers", refused()),
    ]);
    let reading = read(&server).await;
    let said: Vec<_> = reading
        .missing
        .iter()
        .map(|missing| (&missing.read, missing.why))
        .collect();
    let kind = "HorizontalPodAutoscaler".to_string();
    assert_eq!(said, [(&UpgradeRead::Objects { kind }, GapWhy::Forbidden)]);
}

#[tokio::test(start_paused = true)]
async fn a_list_that_is_not_whole_is_not_checked() {
    let endless = json!({"kind": "NodeList", "metadata": {"continue": "more"}, "items": [
        node("n", "v1.31.0"),
    ]});
    for (answer, why) in [
        (
            FakeResponse::json(200, &endless.to_string()),
            GapWhy::TooMuch,
        ),
        (FakeResponse::hang(), GapWhy::Timeout),
        (
            FakeResponse::fail(TransportError::Unreachable {
                server: "https://k8s".to_string(),
                reason: "no route".to_string(),
            }),
            GapWhy::Unreachable,
        ),
        (
            FakeResponse::status(200)
                .content_type("application/json")
                .then_fail(TransportError::BodyInterrupted),
            GapWhy::Unreachable,
        ),
        (FakeResponse::json(200, "<html>"), GapWhy::Failed),
        (FakeResponse::json(200, "{}"), GapWhy::Failed),
        (
            FakeResponse::kube_status(410, "Expired", "no"),
            GapWhy::Failed,
        ),
        (
            FakeResponse::status(200).content_type("text/html"),
            GapWhy::Failed,
        ),
    ] {
        let server = cluster(vec![("/api/v1/nodes", answer)]);
        let reading = read(&server).await;
        assert_eq!(reading.missing, [Missing::of(UpgradeRead::Nodes, why)],);
        assert_eq!(answer_of(&reading, None).versions.kubelets, None);
        assert!(server.requests_to("/api/v1/nodes").len() <= MAX_PAGES);
    }
}

#[tokio::test(start_paused = true)]
async fn a_list_is_read_page_after_page() {
    let server = FakeApiServer::new();
    server.always(
        RouteMatch::get("/api/v1/nodes").query("continue", "a/b=="),
        page("NodeList", &json!([node("two", "v1.31.0")])),
    );
    let first = json!({"kind": "NodeList", "metadata": {"continue": "a/b=="}, "items": [
        node("one", "v1.31.0"),
    ]});
    server.on(
        RouteMatch::get("/api/v1/nodes"),
        FakeResponse::json(200, &first.to_string()),
    );
    let reading = read(&server).await;
    assert_eq!(reading.nodes.expect("read").len(), 2);
}

#[tokio::test(start_paused = true)]
async fn without_the_version_there_is_no_answer() {
    let server = cluster(vec![("/version", refused())]);
    let reading = read(&server).await;
    assert_eq!(answer(known(&reading), None), None);
    assert_eq!(reading.missing[0].read, UpgradeRead::Version);
}

// ---------------------------------------------------------------- the versions

#[test]
fn the_oldest_kubelet_of_a_version() {
    for (target, oldest) in [(24, 22), (27, 25), (28, 25), (29, 26), (32, 29)] {
        assert_eq!(oldest_kubelet(Minor(target)), Minor(oldest), "1.{target}");
    }
}

#[test]
fn the_targets_offered() {
    for (current, targets) in [
        (31, vec![32, 33, 34]),
        (36, vec![37, 38]),
        (37, vec![38]),
        // Past the table, the next one only.
        (38, vec![39]),
        (45, vec![46]),
    ] {
        let reading = Reading {
            version: Some((Minor(current), format!("v1.{current}.0"))),
            ..Reading::default()
        };
        let found = answer_of(&reading, None);
        assert_eq!(
            found.targets,
            targets.into_iter().map(Minor).collect::<Vec<_>>()
        );
        assert_eq!(found.target, Minor(current + 1));
        // One that is not offered is not taken.
        assert_eq!(answer_of(&reading, Some(99)).target, Minor(current + 1));
    }
}

#[tokio::test(start_paused = true)]
async fn the_nodes_by_version_against_the_target() {
    let server = cluster(vec![(
        "/api/v1/nodes",
        page(
            "NodeList",
            &json!([
                node("new-b", "v1.31.4-eks-1"),
                node("new-a", "v1.31.2"),
                node("mid", "v1.29.9-gke.1"),
                node("old-b", "v1.28.3"),
                node("old-a", "v1.28.1+k3s1"),
                node("odd", ""),
            ]),
        ),
    )]);
    let reading = read(&server).await;
    let found = answer_of(&reading, None).versions;
    let kubelets: Vec<_> = found
        .kubelets
        .expect("read")
        .iter()
        .map(|own| (own.minor.0, own.nodes, own.accepted))
        .collect();
    assert_eq!(kubelets, [(28, 2, false), (29, 1, true), (31, 2, true)]);
    assert_eq!((found.findings.sure, found.findings.to_check), (1, 1));
    let old = &found.findings.rows[0];
    assert_eq!(names(&old.about), ["old-a", "old-b"]);
    assert_eq!(
        old.what,
        FindingWhat::KubeletsTooOld {
            minor: Minor(28),
            oldest: Minor(29)
        }
    );
    assert_eq!(found.findings.rows[1].what, FindingWhat::KubeletsUnknown);
    // Two versions further, those in 1.29 are too old as well.
    assert_eq!(answer_of(&reading, Some(33)).versions.findings.sure, 2);
}

// ---------------------------------------------------------------- the APIs

fn flow_schema(name: &str, written: &[(&str, &str, &str)]) -> Value {
    let fields: Vec<Value> = written
        .iter()
        .map(|(manager, version, day)| {
            json!({
                "manager": manager,
                "apiVersion": format!("{FLOW_GROUP}/{version}"),
                "time": format!("2026-12-{day}T10:00:00Z"),
                "operation": "Update",
                "fieldsV1": {"f:spec": {}},
            })
        })
        .collect();
    json!({"metadata": {"name": name, "managedFields": fields}})
}

#[tokio::test(start_paused = true)]
async fn who_wrote_with_the_version_that_leaves_is_to_check() {
    let schemas = json!([
        flow_schema("one", &[("argocd-controller", "v1beta3", "10")]),
        flow_schema(
            "two",
            &[
                ("argocd-controller", "v1beta3", "12"),
                ("argocd-controller", "v1", "11")
            ]
        ),
        // It moved to `v1` since.
        flow_schema("moved", &[("helm", "v1beta3", "01"), ("helm", "v1", "02")]),
        // Kubernetes wrote it, and goes to the target with the cluster.
        flow_schema(
            "own",
            &[(
                "api-priority-and-fairness-config-producer-v1",
                "v1beta3",
                "01"
            )]
        ),
        flow_schema("new", &[("kubectl", "v1", "01")]),
    ]);
    let path = format!("{FLOW}/flowschemas");
    let server = cluster(vec![(path.as_str(), heads(&schemas))]);
    let reading = read(&server).await;
    let found = answer_of(&reading, None).apis;
    assert!(found.known);
    let [flow, level] = found.apis.as_slice() else {
        panic!("two versions leave: {:?}", found.apis);
    };
    assert!(flow.served);
    let [row] = flow.findings.rows.as_slice() else {
        panic!("one manager: {:?}", flow.findings.rows);
    };
    assert!(!row.sure);
    assert_eq!(names(&row.about), ["one", "two"]);
    let FindingWhat::Written { manager, at } = &row.what else {
        panic!("{:?}", row.what);
    };
    assert_eq!(manager, "argocd-controller");
    assert_eq!(
        *at,
        crate::model::time::parse_rfc3339_millis("2026-12-12T10:00:00Z").ok()
    );
    // The cluster does not serve this one: nobody uses it, and it is not asked for.
    assert!(!level.served);
    assert_eq!(level.findings.total(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_call_is_a_fact() {
    let metric = format!(
        "apiserver_requested_deprecated_apis{{group=\"{FLOW_GROUP}\",removed_release=\"1.32\",\
         resource=\"flowschemas\",subresource=\"\",version=\"v1beta3\"}} 1\n"
    );
    let server = cluster(vec![(
        METRICS,
        FakeResponse::status(200)
            .content_type("text/plain")
            .chunk(metric),
    )]);
    let reading = read(&server).await;
    let calls = read_calls(&server).await.expect("read");
    let found = answer(
        Known {
            calls: Some(&calls),
            ..known(&reading)
        },
        None,
    )
    .expect("an answer");
    let row = &found.apis.apis[0].findings.rows[0];
    assert_eq!((row.sure, &row.what), (true, &FindingWhat::Called));
    assert_eq!(row.about.total, 0);
    assert_eq!(found.apis.apis[1].findings.total(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_kind_that_leaves_without_a_replacement() {
    let path = "/apis/policy/v1beta1/podsecuritypolicies";
    let server = FakeApiServer::new();
    // The budgets are asked for in the version that stays, in metadata form here.
    server.always(
        RouteMatch::get("/apis/policy/v1/poddisruptionbudgets").accept(METADATA_MEDIA_TYPE),
        heads(&json!([])),
    );
    let answers = vec![
        (
            "/version",
            FakeResponse::json(200, r#"{"gitVersion":"v1.24.17"}"#),
        ),
        (
            "/apis",
            // A server without aggregated discovery.
            FakeResponse::json(
                200,
                r#"{"kind":"APIGroupList","groups":[{"name":"policy","versions":[
                    {"groupVersion":"policy/v1","version":"v1"},
                    {"groupVersion":"policy/v1beta1","version":"v1beta1"}]}]}"#,
            ),
        ),
        (
            path,
            heads(&json!([{"metadata": {"name": "restricted"}}, {"metadata": {"name": "open"}}])),
        ),
    ];
    answer_with(&server, answers);
    let reading = read(&server).await;
    let found = answer_of(&reading, None).apis;
    let policy = found
        .apis
        .iter()
        .find(|own| own.api.kind == "PodSecurityPolicy")
        .expect("it leaves in 1.25");
    assert_eq!(policy.api.replacement, None);
    let row = &policy.findings.rows[0];
    assert_eq!((row.sure, &row.what), (true, &FindingWhat::KindLeaves));
    assert_eq!(names(&row.about), ["open", "restricted"]);
    assert!(
        server
            .requests()
            .iter()
            .all(|request| request.path != "/apis/policy/v1beta1/poddisruptionbudgets"),
    );
}

// ---------------------------------------------------------------- the drain

#[tokio::test(start_paused = true)]
async fn the_drain_from_what_the_api_server_sends() {
    let owner = json!([{"kind": "ReplicaSet", "name": "r", "controller": true}]);
    let pods = json!([
        {
            "metadata": {
                "namespace": "shop", "name": "web-1", "labels": {"app": "web"},
                "ownerReferences": owner,
            },
            "spec": {"nodeName": "n1", "volumes": [
                {"name": "tmp", "emptyDir": {}},
                {"name": "data", "persistentVolumeClaim": {"claimName": "disk"}},
            ]},
            "status": {"phase": "Running", "conditions": [{"type": "Ready", "status": "True"}]},
        },
        {
            "metadata": {
                "namespace": "kube-system", "name": "etcd-n1",
                "annotations": {"kubernetes.io/config.mirror": "x"},
            },
            "spec": {"nodeName": "n1"},
            "status": {"phase": "Running"},
        },
        {
            "metadata": {"namespace": "default", "name": "toolbox", "labels": null},
            "spec": {"nodeName": "n2", "volumes": null},
            "status": {"phase": "Running"},
        },
    ]);
    let budget = json!([{
        "metadata": {"namespace": "shop", "name": "web", "generation": 2},
        "spec": {"minAvailable": 1, "selector": {"matchLabels": {"app": "web"}}},
        "status": {
            "observedGeneration": 2, "disruptionsAllowed": 0,
            "currentHealthy": 1, "desiredHealthy": 1, "expectedPods": 1,
            "conditions": [{"type": "DisruptionAllowed", "status": "False",
                            "reason": "InsufficientPods"}],
        },
    }]);
    let volumes = json!([
        {"spec": {"local": {"path": "/d"}, "nodeAffinity": {"required": {}},
                  "claimRef": {"namespace": "shop", "name": "disk"}}},
        {"spec": {"csi": {}, "nodeAffinity": {"required": {}},
                  "claimRef": {"namespace": "shop", "name": "network"}}},
    ]);
    let deployments = json!([
        {"metadata": {"namespace": "shop", "name": "web"}, "spec": {"replicas": 1}},
        {"metadata": {"namespace": "shop", "name": "api"}, "spec": {"replicas": 3}},
        {"metadata": {"namespace": "shop", "name": "off"}, "spec": {"replicas": 0}},
    ]);
    let server = cluster(vec![
        ("/api/v1/pods", page("PodList", &pods)),
        (
            "/apis/policy/v1/poddisruptionbudgets",
            page("PodDisruptionBudgetList", &budget),
        ),
        (
            "/api/v1/persistentvolumes",
            page("PersistentVolumeList", &volumes),
        ),
        (
            "/apis/apps/v1/deployments",
            page("DeploymentList", &deployments),
        ),
    ]);
    let found = answer_of(&read(&server).await, None).drain;
    let said: Vec<_> = found
        .findings
        .rows
        .iter()
        .map(|row| (row.about.objects[0].name.as_str(), row.sure, &row.what))
        .collect();
    assert_eq!(
        said,
        [
            (
                "web",
                true,
                &FindingWhat::BudgetNever {
                    needs: 1,
                    covers: 1
                }
            ),
            ("toolbox", true, &FindingWhat::NoController),
            ("web-1", false, &FindingWhat::NodeVolume),
        ],
    );
    assert_eq!(names(&found.single), ["web"]);
    assert_eq!(names(&found.empty_dirs), ["web-1"]);
}

// ---------------------------------------------------------------- the webhooks

fn webhook(name: &str, policy: Option<&str>, service: Option<&str>, resources: &Value) -> Value {
    let client = match service {
        Some(service) => json!({"service": {"namespace": "policy", "name": service}}),
        None => json!({"url": "https://example.com"}),
    };
    json!({"name": name, "failurePolicy": policy, "clientConfig": client,
           "rules": [{"resources": resources}]})
}

#[tokio::test(start_paused = true)]
async fn a_webhook_that_refuses_without_a_ready_pod() {
    let slices = "/apis/discovery.k8s.io/v1/namespaces/policy/endpointslices";
    let validating = json!([{"metadata": {"name": "policy"}, "webhooks": [
        webhook("a.example.com", Some("Fail"), Some("down"), &json!(["pods", "deployments"])),
        // `Fail` is the default.
        webhook("b.example.com", None, Some("down"), &json!(["pods"])),
        webhook("c.example.com", Some("Ignore"), Some("down"), &json!(["pods"])),
        webhook("d.example.com", Some("Fail"), Some("up"), &json!(["pods"])),
        webhook("e.example.com", Some("Fail"), None, &json!(["pods"])),
    ]}]);
    let mutating = json!([{"metadata": {"name": "inject"}, "webhooks": [
        webhook("f.example.com", Some("Fail"), Some("gone"), &json!(["*/*"])),
    ]}, {"metadata": {"name": "empty"}, "webhooks": null}]);
    let server = cluster(vec![
        (
            &format!("{ADMISSION}/validatingwebhookconfigurations"),
            page("ValidatingWebhookConfigurationList", &validating),
        ),
        (
            &format!("{ADMISSION}/mutatingwebhookconfigurations"),
            page("MutatingWebhookConfigurationList", &mutating),
        ),
    ]);
    for (service, endpoints) in [
        (
            "down",
            json!([{"endpoints": [{"conditions": {"ready": false}}]}]),
        ),
        (
            "up",
            json!([{"endpoints": null}, {"endpoints": [{"addresses": ["10.0.0.1"]}]}]),
        ),
        ("gone", json!([])),
    ] {
        server.always(
            RouteMatch::get(slices).query(
                "labelSelector",
                &format!("kubernetes.io/service-name={service}"),
            ),
            page("EndpointSliceList", &endpoints),
        );
    }
    let found = answer_of(&read(&server).await, None).webhooks;
    let said: Vec<_> = found
        .findings
        .rows
        .iter()
        .map(|row| (row.about.objects[0].name.as_str(), &row.what))
        .collect();
    let down = |names: &[&str], service: &str, resources: &[&str]| FindingWhat::WebhookDown {
        names: names.iter().map(ToString::to_string).collect(),
        resources: resources.iter().map(ToString::to_string).collect(),
        service: format!("policy/{service}"),
    };
    assert_eq!(
        said,
        [
            ("inject", &down(&["f.example.com"], "gone", &["*"])),
            (
                "policy",
                &down(
                    &["a.example.com", "b.example.com"],
                    "down",
                    &["deployments", "pods"],
                ),
            ),
        ],
    );
    assert_eq!(found.answering, Some(1));
    assert_eq!(found.outside, 1);
    // One question for each Service.
    assert_eq!(server.requests_to(slices).len(), 3);

    let server = cluster(vec![
        (
            &format!("{ADMISSION}/validatingwebhookconfigurations"),
            page("ValidatingWebhookConfigurationList", &validating),
        ),
        (slices, refused()),
    ]);
    let reading = read(&server).await;
    assert_eq!(
        reading.missing,
        [Missing::of(UpgradeRead::WebhookServices, GapWhy::Forbidden)],
    );
    let found = answer_of(&reading, None).webhooks;
    assert_eq!((found.findings.total(), found.answering), (0, None));
}

// ---------------------------------------------------------------- the releases

fn helm_secret(name: &str, revision: u32, status: &str) -> Value {
    json!({"metadata": {
        "namespace": "shop",
        "name": format!("sh.helm.release.v1.{name}.v{revision}"),
        "labels": {"owner": "helm", "name": name, "version": revision.to_string(),
                   "status": status},
    }})
}

/// The Secret of a revision, whose manifest names these APIs.
fn manifest(server: &FakeApiServer, name: &str, revision: u32, objects: &str, hook: &str) {
    let release = json!({
        "name": name, "version": revision, "manifest": objects,
        "hooks": [{"manifest": hook}],
        "config": {"password": "hunter2"},
    });
    let secret = format!("sh.helm.release.v1.{name}.v{revision}");
    let body = json!({
        "kind": "Secret", "apiVersion": "v1", "type": "helm.sh/release.v1",
        "metadata": {"namespace": "shop", "name": secret, "uid": "u", "resourceVersion": "1"},
        // Helm encodes its text by itself, the API server encodes the bytes of a Secret.
        "data": {"release": STANDARD.encode(STANDARD.encode(release.to_string()))},
    });
    server.always(
        RouteMatch::get(&format!("/api/v1/namespaces/shop/secrets/{secret}")),
        FakeResponse::json(200, &body.to_string()),
    );
}

fn object(api_version: &str, kind: &str) -> String {
    format!("---\napiVersion: {api_version}\nkind: {kind}\nmetadata:\n  name: x\n")
}

#[tokio::test(start_paused = true)]
async fn the_manifests_name_the_apis_that_are_gone_and_those_that_leave() {
    let server = cluster(vec![(
        "/api/v1/secrets",
        heads(&json!([
            helm_secret("web", 3, "deployed"),
            // An upgrade that failed: the next one starts from the deployed revision.
            helm_secret("web", 4, "failed"),
            helm_secret("policies", 7, "deployed"),
            helm_secret("refused", 1, "failed"),
            {"metadata": {"namespace": "shop", "name": "other", "labels": {"owner": "helm"}}},
        ])),
    )]);
    manifest(
        &server,
        "web",
        3,
        &(object("apps/v1", "Deployment")
            + &object("flowcontrol.apiserver.k8s.io/v1beta3", "FlowSchema")),
        &object("resource.k8s.io/v1beta1", "ResourceClaim"),
    );
    manifest(
        &server,
        "policies",
        7,
        &object("policy/v1beta1", "PodSecurityPolicy"),
        "",
    );
    let reading = read(&server).await;
    // Nothing of their content before a click.
    assert!(
        server
            .requests()
            .iter()
            .all(|request| !request.path.contains("/secrets/")),
    );
    let before = answer_of(&reading, None).releases;
    assert_eq!((before.total, before.read), (Some(3), None));

    let revisions: Vec<_> = reading
        .releases()
        .into_iter()
        .map(|own| (own.name, own.revision))
        .collect();
    assert_eq!(
        revisions,
        [
            ("policies".to_string(), 7),
            ("refused".to_string(), 1),
            ("web".to_string(), 3),
        ],
    );
    let manifests = read_manifests(&server, reading.releases()).await;
    // Nothing else of it is kept.
    assert!(!format!("{manifests:?}").contains("hunter2"));
    let found = answer(
        Known {
            manifests: Some((&manifests, 5)),
            ..known(&reading)
        },
        None,
    )
    .expect("an answer")
    .releases
    .read
    .expect("read");
    assert_eq!((found.count, found.failed), (2, 1));
    let said: Vec<_> = found
        .apis
        .iter()
        .map(|own| {
            (
                own.api.kind.as_str(),
                own.gone,
                own.findings.rows[0].about.objects[0].name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            ("PodSecurityPolicy", true, "policies"),
            ("FlowSchema", false, "web"),
        ],
    );
}

// ---------------------------------------------------------------- what is missing

#[test]
fn a_refusal_names_the_right_and_the_account() {
    let of = |read: UpgradeRead, why: GapWhy| gap(&Missing::of(read, why), "prod", Some("jane"));
    let metrics = of(UpgradeRead::Calls, GapWhy::Forbidden);
    assert_eq!(
        metrics.command.as_deref(),
        Some("kubectl auth can-i get /metrics --context=prod")
    );
    assert_eq!(metrics.user.as_deref(), Some("jane"));
    for (read, resource) in [
        (UpgradeRead::Pods, "pods"),
        (
            UpgradeRead::Objects {
                kind: "FlowSchema".to_string(),
            },
            "flowschemas.flowcontrol.apiserver.k8s.io",
        ),
    ] {
        assert_eq!(
            of(read, GapWhy::Forbidden).command,
            Some(format!(
                "kubectl auth can-i list {resource} --all-namespaces --context=prod"
            )),
        );
    }
    let late = of(UpgradeRead::Pods, GapWhy::Timeout);
    assert_eq!((late.command, late.user), (None, None));
}

#[test]
fn a_long_list_is_cut_and_counted() {
    let keys = (0..UPGRADE_MAX_OBJECTS + 5).map(|index| ObjectKey {
        kind: kd_api::Kind::Pod,
        namespace: Some("a".to_string()),
        name: format!("p{index:04}"),
    });
    let list = objects(keys);
    assert_eq!(list.total, UPGRADE_MAX_OBJECTS + 5);
    assert_eq!(list.objects.len(), UPGRADE_MAX_OBJECTS);
}
