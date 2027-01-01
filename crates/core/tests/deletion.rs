//! What keeps an object that somebody deleted, over `FakeApiServer`: what is asked, one test
//! for each thing that can stand in the way, a step that is refused, and one finalizer taken
//! away.

use std::time::Duration;

use http::Method;
use kd_api::deletion::{
    Block, BlockGravity, BlockKind, ControllerSeen, Deletion, FinalizerFacts, KnownFinalizer,
    LeftIn, STUCK_AFTER_MS, Said,
};
use kd_api::freshness::Freshness;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::{Code, Kind, ObjectKey, Scope, UnixMillis};
use kd_core::confirmed::WriteObject;
use kd_core::decode_pod::decode_pod;
use kd_core::deletion::{ReadOutcome, explain, read, read_finalizer, send_removal};
use kd_core::kinds::engine_kind;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::model::{Interner, State};
use kd_core::reach::Refusals;
use serde_json::{Value, json};

const UID: &str = "0b7c1d4e-5f60-4a1b-9c2d-3e4f5a6b7c8d";
/// 2026-12-26T10:00:00Z.
const DELETED: &str = "2026-12-26T10:00:00Z";
const DUE: UnixMillis = 1_798_279_200_000;
/// Long after.
const NOW: UnixMillis = DUE + 3_600_000;

fn kind(group: &str, version: &str, plural: &str, name: &str, namespaced: bool) -> ResourceKind {
    ResourceKind {
        id: ResourceId::of(group, plural),
        kind: engine_kind(group, plural),
        name: name.to_string(),
        group: group.to_string(),
        version: version.to_string(),
        plural: plural.to_string(),
        namespaced,
        can_list: true,
        can_watch: true,
        category: KindCategory::Custom,
        dedicated_page: false,
    }
}

fn kinds() -> KindList {
    KindList {
        kinds: vec![
            kind("", "v1", "pods", "Pod", true),
            kind("", "v1", "namespaces", "Namespace", false),
            kind("", "v1", "secrets", "Secret", true),
            kind(
                "",
                "v1",
                "persistentvolumeclaims",
                "PersistentVolumeClaim",
                true,
            ),
            kind("", "v1", "persistentvolumes", "PersistentVolume", false),
            kind("apps", "v1", "deployments", "Deployment", true),
            kind("apps", "v1", "replicasets", "ReplicaSet", true),
            kind(
                "apiextensions.k8s.io",
                "v1",
                "customresourcedefinitions",
                "CustomResourceDefinition",
                false,
            ),
            kind(
                "argoproj.io",
                "v1alpha1",
                "applications",
                "Application",
                true,
            ),
            kind("example.com", "v1", "widgets", "Widget", true),
        ],
        ..KindList::default()
    }
}

/// The object `name` of the kind `group`/`plural`, being deleted, with `rest` over it.
fn deleted(name: &str, namespace: Option<&str>, finalizers: &[&str], rest: &Value) -> Value {
    let mut object = json!({
        "kind": "Object",
        "metadata": {
            "name": name, "uid": UID, "resourceVersion": "42",
            "deletionTimestamp": DELETED, "deletionGracePeriodSeconds": 0,
            "finalizers": finalizers,
        },
    });
    if let Some(namespace) = namespace {
        object["metadata"]["namespace"] = json!(namespace);
    }
    for (key, value) in rest.as_object().into_iter().flatten() {
        object[key] = value.clone();
    }
    object
}

fn ok(object: &Value) -> FakeResponse {
    FakeResponse::json(200, &object.to_string())
}

/// A list in metadata form; `more`: how many the cluster holds past the page.
fn metadata_list(items: &[Value], more: u32) -> FakeResponse {
    let metadata = match more {
        0 => json!({}),
        more => json!({"continue": "next", "remainingItemCount": more}),
    };
    ok(&json!({"kind": "PartialObjectMetadataList", "metadata": metadata, "items": items}))
}

fn refused() -> FakeResponse {
    FakeResponse::kube_status(403, "Forbidden", "no")
}

fn server(routes: Vec<(&str, FakeResponse)>) -> FakeApiServer {
    let server = FakeApiServer::new();
    for (path, response) in routes {
        server.always(RouteMatch::get(path), response);
    }
    server
}

fn key(group: &str, plural: &str, namespace: Option<&str>, name: &str) -> ObjectKey {
    ObjectKey {
        kind: engine_kind(group, plural),
        namespace: namespace.map(str::to_string),
        name: name.to_string(),
    }
}

/// A Pod of the namespace `shop` as the app watches it.
fn pod(name: &str, rest: &Value) -> Value {
    let mut pod = json!({
        "metadata": {"name": name, "namespace": "shop", "uid": UID},
        "spec": {"nodeName": "worker-1", "containers": [{"name": "app"}]},
        "status": {"phase": "Running",
            "conditions": [{"type": "Ready", "status": "True"}]},
    });
    for (pointer, value) in rest.as_object().into_iter().flatten() {
        let (parent, field) = pointer.rsplit_once('/').expect("a pointer");
        pod.pointer_mut(parent).expect("its parent")[field] = value.clone();
    }
    pod
}

fn state_with(pods: &[Value], freshness: Freshness) -> State {
    let mut state = State::new();
    let mut interner = Interner::default();
    for pod in pods {
        state.upsert_pod(decode_pod(&pod.to_string(), &mut interner).expect("a Pod"));
    }
    let scope = Scope {
        kind: Kind::Pod,
        namespace: None,
    };
    state.set_freshness(scope, freshness);
    state
}

fn state(pods: &[Value]) -> State {
    state_with(pods, Freshness::Live)
}

async fn outcome(server: &FakeApiServer, object: &ObjectKey, refused: &Refusals) -> ReadOutcome {
    let kinds = kinds();
    let kind = kinds
        .kinds
        .iter()
        .find(|kind| kind.kind == object.kind)
        .expect("a kind the cluster serves");
    let reading = read(server, object, kind, &kinds, refused);
    tokio::time::timeout(Duration::from_secs(20), reading)
        .await
        .expect("an answer in time")
}

async fn why_at(
    server: &FakeApiServer,
    object: &ObjectKey,
    state: &State,
    now: UnixMillis,
) -> Deletion {
    match outcome(server, object, &Refusals::default()).await {
        ReadOutcome::Read(facts) => explain(&facts, None, state, now),
        other => panic!("not read: {other:?}"),
    }
}

async fn why(server: &FakeApiServer, object: &ObjectKey, state: &State) -> Deletion {
    why_at(server, object, state, NOW).await
}

fn paths(server: &FakeApiServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|sent| sent.path.clone())
        .collect()
}

fn first(deletion: &Deletion) -> &Block {
    deletion.blocks.first().expect("something keeps it")
}

// ------------------------------------------------------------------ the claim and its Pods

const CLAIM: &str = "/api/v1/namespaces/shop/persistentvolumeclaims/data";

fn claim() -> ObjectKey {
    key("", "persistentvolumeclaims", Some("shop"), "data")
}

fn claim_server() -> FakeApiServer {
    let object = deleted(
        "data",
        Some("shop"),
        &["kubernetes.io/pvc-protection"],
        &json!({}),
    );
    server(vec![(CLAIM, ok(&object))])
}

fn using(name: &str, rest: &Value) -> Value {
    let mut rest = rest.clone();
    rest["/spec/volumes"] =
        json!([{"name": "data", "persistentVolumeClaim": {"claimName": "data"}}]);
    pod(name, &rest)
}

#[tokio::test]
async fn the_pods_that_use_a_claim_keep_it_and_nothing_more_is_asked() {
    let server = claim_server();
    let pods = [
        using("web-0", &json!({})),
        // It ended, and holds the claim until it is deleted.
        using("web-1", &json!({"/status/phase": "Succeeded"})),
        // No Node yet: it holds nothing.
        using("web-2", &json!({"/spec/nodeName": null})),
        pod("other", &json!({})),
    ];
    let deletion = why(&server, &claim(), &state(&pods)).await;
    assert_eq!(paths(&server), [CLAIM]);
    assert_eq!(deletion.blocks.len(), 1, "{:?}", deletion.blocks);
    let block = first(&deletion);
    let BlockKind::PodsUseClaim { pods, more: 0 } = &block.what else {
        panic!("{block:?}");
    };
    let names: Vec<(&str, bool)> = pods
        .iter()
        .map(|pod| (pod.key.name.as_str(), pod.ended))
        .collect();
    assert_eq!(names, [("web-0", false), ("web-1", true)]);
    assert_eq!(block.gravity, BlockGravity::Waits);
    assert!(block.certain);
    assert_eq!(block.finalizers, [0]);
    assert!(deletion.stuck && !deletion.fails(), "it waits: not broken");
    assert_eq!(
        deletion.finalizers[0].known,
        Some(KnownFinalizer::ClaimProtection)
    );
}

/// What rests on a list of Pods that is old is less sure, and keeps its place (B6).
#[tokio::test]
async fn offline_the_pods_that_keep_an_object_stay_its_cause() {
    let claim_held = deleted(
        "data",
        Some("shop"),
        &["example.com/keep", "kubernetes.io/pvc-protection"],
        &json!({}),
    );
    let server = server(vec![(CLAIM, ok(&claim_held))]);
    let pods = [using("web-0", &json!({}))];
    let old = Freshness::PossiblyStale { last_proof: 1 };
    for (freshness, certain) in [(Freshness::Live, true), (old, false)] {
        let deletion = why(&server, &claim(), &state_with(&pods, freshness)).await;
        let block = first(&deletion);
        assert!(
            matches!(block.what, BlockKind::PodsUseClaim { .. }),
            "{:?}",
            deletion.blocks
        );
        assert_eq!(block.certain, certain);
        assert_eq!(deletion.blocks[1].what, BlockKind::Finalizer);
    }
}

#[tokio::test]
async fn a_claim_no_pod_uses_only_says_its_finalizer() {
    let deletion = why(&claim_server(), &claim(), &state(&[])).await;
    assert_eq!(first(&deletion).what, BlockKind::Finalizer);
    // The Pods are not followed: what uses the claim cannot be known, and is said.
    let forbidden = Freshness::Forbidden { at: 1 };
    let deletion = why(&claim_server(), &claim(), &state_with(&[], forbidden)).await;
    assert_eq!(first(&deletion).what, BlockKind::Finalizer);
    assert_eq!(
        deletion.unread,
        [ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "pods".to_string(),
        }]
    );
}

#[tokio::test]
async fn a_deletion_that_has_just_begun_is_not_stuck() {
    let server = claim_server();
    let pods = state(&[using("web-0", &json!({}))]);
    for (after, stuck) in [
        (5_000, false),
        (STUCK_AFTER_MS - 1, false),
        (STUCK_AFTER_MS, true),
    ] {
        let deletion = why_at(&server, &claim(), &pods, DUE + after).await;
        assert_eq!(deletion.stuck, stuck, "{after} ms after");
    }
}

// ------------------------------------------------------------------ the Namespace

const NAMESPACE: &str = "/api/v1/namespaces/shop";

fn namespace(conditions: &Value) -> Value {
    deleted(
        "shop",
        None,
        &[],
        &json!({"spec": {"finalizers": ["kubernetes"]},
            "status": {"phase": "Terminating", "conditions": conditions}}),
    )
}

fn shop() -> ObjectKey {
    key("", "namespaces", None, "shop")
}

fn remaining(message: &str) -> Value {
    json!([
        {"type": "NamespaceDeletionDiscoveryFailure", "status": "False",
            "reason": "ResourcesDiscovered", "message": "All resources successfully discovered"},
        {"type": "NamespaceContentRemaining", "status": "True",
            "reason": "SomeResourcesRemain", "message": message},
    ])
}

#[tokio::test]
async fn a_namespace_names_the_objects_it_still_holds() {
    let message = "Some resources are remaining: secrets. has 1 resource instances, \
        widgets.example.com has 62 resource instances, gadgets.other.io has 2 resource instances";
    let secret = json!({"metadata": {"name": "token", "namespace": "shop",
        "deletionTimestamp": DELETED}});
    let widget = json!({"metadata": {"name": "blue", "namespace": "shop",
        "deletionTimestamp": DELETED, "finalizers": ["example.com/cleanup"]}});
    let server = server(vec![
        (NAMESPACE, ok(&namespace(&remaining(message)))),
        (
            "/api/v1/namespaces/shop/secrets",
            metadata_list(&[secret], 0),
        ),
        (
            "/apis/example.com/v1/namespaces/shop/widgets",
            metadata_list(&[widget], 61),
        ),
    ]);
    let deletion = why(&server, &shop(), &state(&[])).await;
    let block = first(&deletion);
    let BlockKind::ObjectsLeft { left } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(left.inside, LeftIn::Namespace);
    assert_eq!(left.total, Some(65));
    let kinds: Vec<(&str, Option<&str>, Option<u32>)> = left
        .kinds
        .iter()
        .map(|kind| {
            (
                kind.resource.as_str(),
                kind.kind_name.as_deref(),
                kind.count,
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("secrets", Some("Secret"), Some(1)),
            ("widgets.example.com", Some("Widget"), Some(62)),
            // Not served any more: counted, and not named.
            ("gadgets.other.io", None, Some(2)),
        ]
    );
    // The one a finalizer keeps first.
    let names: Vec<&str> = left
        .objects
        .iter()
        .map(|object| object.key.name.as_str())
        .collect();
    assert_eq!(names, ["blue", "token"]);
    assert_eq!(left.objects[0].finalizers, ["example.com/cleanup"]);
    assert!(block.certain && block.gravity == BlockGravity::Waits);
    assert_eq!(
        deletion.finalizers[0].known,
        Some(KnownFinalizer::NamespaceContent)
    );
    assert!(
        !deletion.can_remove(&deletion.finalizers[0]),
        "never the one a Namespace keeps in its spec"
    );
    // Every list asks for the metadata only, one page of it.
    for sent in server.requests().iter().skip(1) {
        let accept = sent.accept().unwrap_or_default();
        assert!(accept.contains("as=PartialObjectMetadataList"), "{accept}");
        let limit = ("limit".to_string(), "50".to_string());
        assert!(sent.query_pairs().contains(&limit), "{:?}", sent.query);
    }
}

#[tokio::test]
async fn an_api_that_does_not_answer_blocks_a_namespace() {
    let message = "Discovery failed for some groups, 1 failing: unable to retrieve the \
        complete list of server APIs: metrics.k8s.io/v1beta1: the server is currently unable \
        to handle the request";
    let conditions = json!([{"type": "NamespaceDeletionDiscoveryFailure", "status": "True",
        "reason": "DiscoveryFailed", "message": message}]);
    let api_service = "/apis/apiregistration.k8s.io/v1/apiservices/v1beta1.metrics.k8s.io";
    let down = json!({"kind": "APIService", "metadata": {"name": "v1beta1.metrics.k8s.io"},
        "spec": {"service": {"namespace": "kube-system", "name": "metrics-server"}},
        "status": {"conditions": [{"type": "Available", "status": "False",
            "reason": "MissingEndpoints", "message": "endpoints for service/metrics-server have \
                no addresses", "lastTransitionTime": DELETED}]}});
    let server = server(vec![
        (NAMESPACE, ok(&namespace(&conditions))),
        (api_service, ok(&down)),
    ]);
    let deletion = why(&server, &shop(), &state(&[])).await;
    let block = first(&deletion);
    let BlockKind::ApiServiceDown { service } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(service.group_version, "metrics.k8s.io/v1beta1");
    assert_eq!(service.key.name, "v1beta1.metrics.k8s.io");
    let said = service.said.as_ref().expect("what it says");
    assert_eq!(
        (said.reason.as_str(), said.at),
        ("MissingEndpoints", Some(DUE))
    );
    let behind = service.service.as_ref().expect("its Service");
    assert_eq!(behind.name, "metrics-server");
    assert!(block.certain && deletion.fails(), "it is broken");
}

#[tokio::test]
async fn an_api_that_answers_again_is_only_a_lead() {
    let conditions = json!([{"type": "NamespaceDeletionDiscoveryFailure", "status": "True",
        "message": "…: metrics.k8s.io/v1beta1: the server is currently unable"}]);
    let api_service = "/apis/apiregistration.k8s.io/v1/apiservices/v1beta1.metrics.k8s.io";
    let up = json!({"kind": "APIService", "metadata": {"name": "v1beta1.metrics.k8s.io"},
        "status": {"conditions": [{"type": "Available", "status": "True"}]}});
    let answers = server(vec![
        (NAMESPACE, ok(&namespace(&conditions))),
        (api_service, ok(&up)),
    ]);
    let deletion = why(&answers, &shop(), &state(&[])).await;
    assert!(!first(&deletion).certain);
    // The right to read it is missing: named, and still a lead.
    let hidden = server(vec![
        (NAMESPACE, ok(&namespace(&conditions))),
        (api_service, refused()),
    ]);
    let deletion = why(&hidden, &shop(), &state(&[])).await;
    assert!(!first(&deletion).certain);
    assert_eq!(
        deletion.unread,
        [ChainRead::Forbidden {
            verb: "get".to_string(),
            resource: "apiservices.apiregistration.k8s.io".to_string(),
        }]
    );
    // It does not exist any more: the group is gone for good.
    let gone = server(vec![(NAMESPACE, ok(&namespace(&conditions)))]);
    let deletion = why(&gone, &shop(), &state(&[])).await;
    assert!(first(&deletion).certain);
}

#[tokio::test]
async fn a_failed_deletion_in_a_namespace_is_told_from_a_wait() {
    let failure = |message: &str| {
        namespace(
            &json!([{"type": "NamespaceDeletionContentFailure", "status": "True",
            "reason": "ContentDeletionFailed", "message": message}]),
        )
    };
    let webhook = "Failed to delete all resource types, 1 remaining: Internal error occurred: \
        failed calling webhook \"check.example.com\"";
    let server_with = |object: Value| server(vec![(NAMESPACE, ok(&object))]);
    let deletion = why(&server_with(failure(webhook)), &shop(), &state(&[])).await;
    let block = first(&deletion);
    let BlockKind::DeletionFailed { said } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(said.reason, "ContentDeletionFailed");
    assert!(said.message.contains("check.example.com"));
    assert!(deletion.fails());
    let waits = "Failed to delete all resource types, 1 remaining: unexpected items still \
        remain in namespace: shop for gvr: /v1, Resource=pods";
    let deletion = why(&server_with(failure(waits)), &shop(), &state(&[])).await;
    assert_eq!(first(&deletion).what, BlockKind::Finalizer);
    assert!(!deletion.fails());
}

#[tokio::test]
async fn a_list_that_is_refused_is_named_and_not_asked_again() {
    let message = "Some resources are remaining: secrets. has 4 resource instances";
    let secrets = "/api/v1/namespaces/shop/secrets";
    let server = server(vec![
        (NAMESPACE, ok(&namespace(&remaining(message)))),
        (secrets, refused()),
    ]);
    let ReadOutcome::Read(facts) = outcome(&server, &shop(), &Refusals::default()).await else {
        panic!("not read");
    };
    let deletion = explain(&facts, None, &state(&[]), NOW);
    let block = first(&deletion);
    let BlockKind::ObjectsLeft { left } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(left.total, Some(4), "the count is still said");
    assert!(left.objects.is_empty());
    assert_eq!(
        deletion.unread,
        [ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "secrets".to_string(),
        }]
    );
    let ReadOutcome::Read(again) = outcome(&server, &shop(), &facts.refused).await else {
        panic!("not read");
    };
    assert_eq!(paths(&server), [NAMESPACE, secrets, NAMESPACE]);
    let deletion = explain(&again, None, &state(&[]), NOW);
    assert_eq!(deletion.unread.len(), 1, "said again without asking");
}

/// Neither a watch nor the list of a table.
#[tokio::test]
async fn an_object_or_a_list_the_server_fails_to_give_was_not_read() {
    let down = || FakeResponse::kube_status(500, "InternalError", "etcd is gone");
    let failed = ChainRead::Failed {
        code: Code::ReadFailed,
    };
    let cluster = server(vec![(NAMESPACE, down())]);
    assert_eq!(
        outcome(&cluster, &shop(), &Refusals::default()).await,
        ReadOutcome::Unread(failed.clone())
    );
    let message = "Some resources are remaining: secrets. has 4 resource instances";
    let cluster = server(vec![
        (NAMESPACE, ok(&namespace(&remaining(message)))),
        ("/api/v1/namespaces/shop/secrets", down()),
    ]);
    assert_eq!(why(&cluster, &shop(), &state(&[])).await.unread, [failed]);
}

// ------------------------------------------------------------------ the definition

#[tokio::test]
async fn a_definition_waits_for_the_objects_of_its_kind() {
    let object = deleted(
        "widgets.example.com",
        None,
        &["customresourcecleanup.apiextensions.k8s.io"],
        &json!({
            "spec": {"group": "example.com", "scope": "Namespaced",
                "names": {"plural": "widgets", "kind": "Widget"},
                "versions": [{"name": "v1alpha1", "served": true, "storage": false},
                    {"name": "v1", "served": true, "storage": true}]},
            "status": {"conditions": [{"type": "Terminating", "status": "True",
                "reason": "InstanceDeletionInProgress", "message": "CustomResource deletion is \
                    in progress"}]},
        }),
    );
    let path = "/apis/apiextensions.k8s.io/v1/customresourcedefinitions/widgets.example.com";
    let widget = json!({"metadata": {"name": "blue", "namespace": "shop",
        "finalizers": ["example.com/cleanup"], "deletionTimestamp": DELETED}});
    let server = server(vec![
        (path, ok(&object)),
        ("/apis/example.com/v1/widgets", metadata_list(&[widget], 0)),
    ]);
    let definition = key(
        "apiextensions.k8s.io",
        "customresourcedefinitions",
        None,
        "widgets.example.com",
    );
    let deletion = why(&server, &definition, &state(&[])).await;
    let block = first(&deletion);
    let BlockKind::ObjectsLeft { left } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!((left.inside, left.total), (LeftIn::Definition, Some(1)));
    assert_eq!(
        left.objects[0].key,
        key("example.com", "widgets", Some("shop"), "blue")
    );
    assert_eq!(block.finalizers, [0]);
}

// ------------------------------------------------------------------ the Pod and its Node

const POD: &str = "/api/v1/namespaces/shop/pods/web-0";
const NODE: &str = "/api/v1/nodes/worker-2";

fn web() -> ObjectKey {
    key("", "pods", Some("shop"), "web-0")
}

fn deleted_pod(finalizers: &[&str]) -> Value {
    let mut object = deleted(
        "web-0",
        Some("shop"),
        finalizers,
        &json!({
            "kind": "Pod",
            "spec": {"nodeName": "worker-2"},
            "status": {"phase": "Running", "containerStatuses": [
                {"name": "app", "state": {"running": {}}},
                {"name": "log", "state": {"terminated": {"exitCode": 0}}}]},
        }),
    );
    object["metadata"]["deletionGracePeriodSeconds"] = json!(30);
    object
}

fn node(ready: &str) -> Value {
    json!({"kind": "Node", "metadata": {"name": "worker-2"},
        "status": {"conditions": [{"type": "Ready", "status": ready,
            "reason": "NodeStatusUnknown", "message": "Kubelet stopped posting node status.",
            "lastTransitionTime": DELETED}]}})
}

#[tokio::test]
async fn a_pod_whose_node_does_not_answer_can_be_forced() {
    let server = server(vec![
        (POD, ok(&deleted_pod(&[]))),
        (NODE, ok(&node("Unknown"))),
    ]);
    let deletion = why(&server, &web(), &state(&[])).await;
    // The time of Kubernetes is the end of the grace period.
    assert_eq!(deletion.due_at, DUE);
    assert_eq!(deletion.requested_at, DUE - 30_000);
    assert_eq!(deletion.grace_seconds, 30);
    let block = first(&deletion);
    let BlockKind::NodeDown { node } = &block.what else {
        panic!("{block:?}");
    };
    assert!(node.exists);
    assert_eq!(
        node.said.as_ref().map(|said| said.reason.as_str()),
        Some("NodeStatusUnknown")
    );
    assert!(deletion.fails() && deletion.can_force());
}

#[tokio::test]
async fn a_pod_whose_node_answers_is_not_forced() {
    let answers = server(vec![
        (POD, ok(&deleted_pod(&[]))),
        (NODE, ok(&node("True"))),
    ]);
    let deletion = why(&answers, &web(), &state(&[])).await;
    let block = first(&deletion);
    let BlockKind::StillRunning { containers, .. } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(containers, &["app"], "the other one stopped");
    assert!(!block.certain && !deletion.fails() && !deletion.can_force());
    // The Node cannot be read: nothing is said of it, and nothing is forced.
    let hidden = server(vec![(POD, ok(&deleted_pod(&[]))), (NODE, refused())]);
    let deletion = why(&hidden, &web(), &state(&[])).await;
    assert!(deletion.blocks.is_empty() && !deletion.can_force());
    assert_eq!(deletion.unread.len(), 1);
}

#[tokio::test]
async fn a_finalizer_keeps_a_pod_whose_node_is_gone() {
    let object = deleted_pod(&["batch.kubernetes.io/job-tracking"]);
    let server = server(vec![(POD, ok(&object))]);
    let deletion = why(&server, &web(), &state(&[])).await;
    assert_eq!(first(&deletion).what, BlockKind::Finalizer);
    assert!(!deletion.can_force(), "it would stay all the same");
}

// ------------------------------------------------------------------ the volume

#[tokio::test]
async fn a_volume_still_bound_or_whose_disk_stays_says_so() {
    let volume = |finalizers: &[&str], status: Value| {
        let object = deleted(
            "pv-1",
            None,
            finalizers,
            &json!({"spec": {"claimRef": {"namespace": "shop", "name": "data"}},
                "status": status}),
        );
        server(vec![("/api/v1/persistentvolumes/pv-1", ok(&object))])
    };
    let pv = key("", "persistentvolumes", None, "pv-1");
    let bound = volume(&["kubernetes.io/pv-protection"], json!({"phase": "Bound"}));
    let deletion = why(&bound, &pv, &state(&[])).await;
    assert_eq!(
        first(&deletion).what,
        BlockKind::ClaimBound {
            claim: Some(claim())
        }
    );
    let failed = volume(
        &["external-provisioner.volume.kubernetes.io/finalizer"],
        json!({"phase": "Failed", "reason": "VolumeFailedDelete",
            "message": "Delete \"https://bot:kd-witness@disks.test/vol-0a1?key=kd-witness\": in use"}),
    );
    let deletion = why(&failed, &pv, &state(&[])).await;
    let block = first(&deletion);
    assert!(
        matches!(&block.what, BlockKind::DeletionFailed { said }
            if said.reason == "VolumeFailedDelete"
                && said.message == "Delete \"https://disks.test/vol-0a1?…\": in use"),
        "{block:?}"
    );
    assert_eq!(block.finalizers, [0]);
    assert!(deletion.fails());
}

// ------------------------------------------------------------------ the controllers

const APPLICATION: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/checkout";

fn checkout() -> ObjectKey {
    key("argoproj.io", "applications", Some("argocd"), "checkout")
}

fn application(conditions: &Value) -> FakeApiServer {
    let object = deleted(
        "checkout",
        Some("argocd"),
        &[
            "resources-finalizer.argocd.argoproj.io",
            "example.com/cleanup",
        ],
        &json!({"status": {"conditions": conditions}}),
    );
    server(vec![(APPLICATION, ok(&object))])
}

fn controller(ready: bool) -> Value {
    let status = if ready { "True" } else { "False" };
    pod(
        "argocd-application-controller-0",
        &json!({"/metadata/labels": {"app.kubernetes.io/name": "argocd-application-controller"},
            "/status/conditions": [{"type": "Ready", "status": status}]}),
    )
}

#[tokio::test]
async fn a_controller_without_a_ready_pod_is_a_probable_cause() {
    let server = application(&json!([]));
    let deletion = why(&server, &checkout(), &state(&[controller(false)])).await;
    assert_eq!(
        paths(&server),
        [APPLICATION],
        "the Pods are watched already"
    );
    let block = first(&deletion);
    let BlockKind::ControllerDown { controller: seen } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(seen.name, "argocd-application-controller");
    assert!(
        matches!(&seen.seen, ControllerSeen::Pods { ready: 0, total: 1, pod, .. }
            if pod.name == "argocd-application-controller-0"),
        "{seen:?}"
    );
    assert_eq!(block.finalizers, [0]);
    assert!(!block.certain, "another one may do its work");
    assert!(deletion.fails());
    // The other finalizer is not known: its domain is a hint, nothing more.
    let other = &deletion.finalizers[1];
    assert_eq!((other.known, other.controller.is_none()), (None, true));
    assert_eq!(other.domain(), Some("example.com"));
    assert_eq!(deletion.blocks[1].what, BlockKind::Finalizer);
    assert_eq!(deletion.blocks[1].finalizers, [1]);
}

#[tokio::test]
async fn a_controller_that_runs_or_cannot_be_seen_is_not_blamed() {
    let server = application(&json!([]));
    let deletion = why(&server, &checkout(), &state(&[controller(true)])).await;
    assert!(
        deletion
            .blocks
            .iter()
            .all(|block| block.what == BlockKind::Finalizer),
        "{:?}",
        deletion.blocks
    );
    assert!(!deletion.fails());
    // No Pod has its label: it may be gone, or installed another way.
    let deletion = why(&server, &checkout(), &state(&[])).await;
    let missing = deletion
        .blocks
        .iter()
        .find(|block| matches!(block.what, BlockKind::ControllerDown { .. }))
        .expect("said");
    assert!(!missing.certain && missing.gravity == BlockGravity::Waits);
    assert!(!deletion.fails());
    // The app does not follow every Pod: it says that it cannot know.
    let partial = state_with(&[controller(false)], Freshness::Untracked);
    let deletion = why(&server, &checkout(), &partial).await;
    let seen = deletion.finalizers[0]
        .controller
        .as_ref()
        .map(|hop| hop.seen.clone());
    assert_eq!(seen, Some(ControllerSeen::Unknown));
    assert!(!deletion.fails());
    // Offline, what its list said last stays.
    let old = Freshness::PossiblyStale { last_proof: 1 };
    let deletion = why(&server, &checkout(), &state_with(&[controller(false)], old)).await;
    assert!(deletion.fails(), "{:?}", deletion.blocks);
}

#[tokio::test]
async fn what_argo_cd_could_not_delete_comes_first() {
    let server = application(&json!([{"type": "DeletionError",
        "message": "services \"checkout\" is forbidden", "lastTransitionTime": DELETED}]));
    let deletion = why(&server, &checkout(), &state(&[controller(false)])).await;
    let block = first(&deletion);
    let BlockKind::DeletionFailed { said } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(said.source, "DeletionError");
    assert!(block.certain);
}

// ------------------------------------------------------------------ what it owns

#[tokio::test]
async fn a_foreground_deletion_waits_for_what_blocks_it() {
    let object = deleted("web", Some("shop"), &["foregroundDeletion"], &json!({}));
    let owned = |name: &str, uid: &str, blocks: bool| {
        json!({"metadata": {"name": name, "namespace": "shop", "ownerReferences": [
            {"uid": uid, "controller": true, "blockOwnerDeletion": blocks}]}})
    };
    let server = server(vec![
        ("/apis/apps/v1/namespaces/shop/deployments/web", ok(&object)),
        (
            "/apis/apps/v1/namespaces/shop/replicasets",
            metadata_list(
                &[
                    owned("web-1", UID, true),
                    owned("web-2", UID, false),
                    owned("api-1", "another", true),
                ],
                0,
            ),
        ),
    ]);
    let deployment = key("apps", "deployments", Some("shop"), "web");
    let deletion = why(&server, &deployment, &state(&[])).await;
    let block = first(&deletion);
    let BlockKind::ObjectsLeft { left } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!((left.inside, left.total), (LeftIn::Owner, Some(1)));
    assert_eq!(left.objects[0].key.name, "web-1");
    assert_eq!(left.objects[0].due_at, None, "nobody asked for it yet");
}

#[tokio::test]
async fn the_pods_of_a_replica_set_come_from_what_is_watched() {
    let object = deleted("web-1", Some("shop"), &["foregroundDeletion"], &json!({}));
    let path = "/apis/apps/v1/namespaces/shop/replicasets/web-1";
    let server = server(vec![(path, ok(&object))]);
    let owned = pod(
        "web-1-abcde",
        &json!({"/metadata/ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet",
            "name": "web-1", "uid": UID, "controller": true, "blockOwnerDeletion": true}]}),
    );
    let replica_set = key("apps", "replicasets", Some("shop"), "web-1");
    let deletion = why(
        &server,
        &replica_set,
        &state(&[owned, pod("other", &json!({}))]),
    )
    .await;
    assert_eq!(paths(&server), [path]);
    let block = first(&deletion);
    let BlockKind::ObjectsLeft { left } = &block.what else {
        panic!("{block:?}");
    };
    assert_eq!(left.objects.len(), 1);
    assert_eq!(left.objects[0].key.name, "web-1-abcde");
}

// ------------------------------------------------------------------ any other object

const WIDGET: &str = "/apis/example.com/v1/namespaces/shop/widgets/blue";

fn blue() -> ObjectKey {
    key("example.com", "widgets", Some("shop"), "blue")
}

#[tokio::test]
async fn an_unknown_object_says_its_failing_condition_and_the_newest_event() {
    let object = deleted(
        "blue",
        Some("shop"),
        &["example.com/cleanup"],
        &json!({"status": {"conditions": [
            {"type": "Ready", "status": "True", "message": "fine"},
            {"type": "Synced", "status": "False", "reason": "ReconcileError",
                "message": "cannot delete https://bot:kd-witness@s3.test/bucket",
                "lastTransitionTime": DELETED}]}}),
    );
    let server = server(vec![(WIDGET, ok(&object))]);
    let ReadOutcome::Read(facts) = outcome(&server, &blue(), &Refusals::default()).await else {
        panic!("not read");
    };
    let event = |at: UnixMillis| Said {
        source: "Event".to_string(),
        reason: "DeleteFailed".to_string(),
        message: "again".to_string(),
        at: Some(at),
    };
    let reason = |warning: Option<&Said>| {
        let said = explain(&facts, warning, &state(&[]), NOW).said;
        said.map(|said| said.reason)
    };
    let own = explain(&facts, None, &state(&[]), NOW).said;
    let own = own.map(|said| said.message);
    assert_eq!(own.as_deref(), Some("cannot delete https://s3.test/bucket"));
    assert_eq!(reason(None).as_deref(), Some("ReconcileError"));
    assert_eq!(
        reason(Some(&event(DUE + 1))).as_deref(),
        Some("DeleteFailed")
    );
    assert_eq!(
        reason(Some(&event(DUE - 1))).as_deref(),
        Some("ReconcileError"),
        "from before the deletion"
    );
}

#[tokio::test]
async fn an_object_that_is_gone_or_new_again_ends_the_reading() {
    let empty = server(Vec::new());
    let none = Refusals::default();
    assert_eq!(outcome(&empty, &blue(), &none).await, ReadOutcome::Gone);
    let new = json!({"kind": "Widget", "metadata": {"name": "blue", "uid": "new"}});
    let new = server(vec![(WIDGET, ok(&new))]);
    assert_eq!(outcome(&new, &blue(), &none).await, ReadOutcome::Gone);
    let hidden = server(vec![(WIDGET, refused())]);
    assert_eq!(
        outcome(&hidden, &blue(), &none).await,
        ReadOutcome::Unread(ChainRead::Forbidden {
            verb: "get".to_string(),
            resource: "widgets.example.com".to_string(),
        })
    );
}

#[tokio::test]
async fn a_secret_is_read_in_metadata_form_only() {
    let path = "/api/v1/namespaces/shop/secrets/token";
    let mut object = deleted("token", Some("shop"), &["example.com/cleanup"], &json!({}));
    object["kind"] = json!("PartialObjectMetadata");
    let server = server(vec![(path, ok(&object))]);
    let secret = key("", "secrets", Some("shop"), "token");
    let deletion = why(&server, &secret, &state(&[])).await;
    assert_eq!(deletion.finalizers[0].name, "example.com/cleanup");
    let sent = server.requests();
    assert_eq!(sent.len(), 1);
    let accept = sent[0].accept().unwrap_or_default();
    assert!(accept.contains("as=PartialObjectMetadata"), "{accept}");
}

// ------------------------------------------------------------------ one finalizer taken away

fn widget_object() -> WriteObject {
    WriteObject {
        group: "example.com".to_string(),
        version: "v1".to_string(),
        plural: "widgets".to_string(),
        namespace: Some("shop".to_string()),
        name: "blue".to_string(),
        uid: UID.to_string(),
        kind_name: "Widget".to_string(),
    }
}

/// The metadata of the object, being deleted or not.
fn metadata(finalizers: &[&str], deleting: bool) -> Value {
    let mut object = deleted("blue", Some("shop"), finalizers, &json!({}));
    object["kind"] = json!("PartialObjectMetadata");
    if !deleting {
        object["metadata"]["deletionTimestamp"] = Value::Null;
    }
    object
}

fn writable(object: &Value) -> FakeApiServer {
    let server = server(vec![(WIDGET, ok(object))]);
    server.always(
        RouteMatch::new(Method::PATCH, WIDGET),
        FakeResponse::json(200, "{}"),
    );
    server
}

#[tokio::test]
async fn one_finalizer_is_taken_away_and_the_others_stay() {
    let server = writable(&metadata(
        &["example.com/cleanup", "example.com/audit"],
        true,
    ));
    let object = widget_object();
    let shown = read_finalizer(&server, &object, "example.com/cleanup")
        .await
        .expect("what the popup says");
    assert_eq!(
        shown,
        FinalizerFacts {
            finalizer: "example.com/cleanup".to_string(),
            known: None,
            others: 1,
        }
    );
    assert_eq!(send_removal(&server, &object, &shown).await, Ok(200));
    let sent = server.requests();
    assert_eq!(sent.len(), 3, "a read for the popup, a read, one change");
    let patch = &sent[2];
    assert_eq!(patch.method, Method::PATCH);
    let body: Value = serde_json::from_slice(&patch.body).expect("a JSON body");
    assert_eq!(
        body,
        json!({"metadata": {"uid": UID, "resourceVersion": "42",
            "finalizers": ["example.com/audit"]}})
    );
    for sent in &sent {
        let accept = sent.accept().unwrap_or_default();
        assert!(accept.contains("as=PartialObjectMetadata"), "{accept}");
    }
}

#[tokio::test]
async fn nothing_is_sent_when_the_finalizer_must_not_go() {
    let object = widget_object();
    let shown = FinalizerFacts {
        finalizer: "example.com/cleanup".to_string(),
        known: None,
        others: 0,
    };
    let mut replaced = metadata(&["example.com/cleanup"], true);
    replaced["metadata"]["uid"] = json!("another");
    let mut whole = metadata(&["example.com/cleanup"], true);
    whole["kind"] = json!("Widget");
    for (found, code) in [
        (
            metadata(&["example.com/cleanup"], false),
            Code::WriteNotDeleting,
        ),
        (
            metadata(&["example.com/audit"], true),
            Code::WriteFinalizerGone,
        ),
        // Another one came or went: what the popup said is not true any more.
        (
            metadata(&["example.com/cleanup", "example.com/audit"], true),
            Code::WriteConflict,
        ),
        (replaced, Code::WriteConflict),
        (whole, Code::WatchMetadataUnsupported),
    ] {
        let server = writable(&found);
        let refused = send_removal(&server, &object, &shown)
            .await
            .expect_err("refused");
        assert_eq!(refused.code, code);
        assert_eq!(server.requests().len(), 1, "only the read: {code:?}");
    }
}

#[tokio::test]
async fn a_refused_removal_says_it() {
    let server = server(vec![(
        WIDGET,
        ok(&metadata(&["example.com/cleanup"], true)),
    )]);
    server.always(RouteMatch::new(Method::PATCH, WIDGET), refused());
    let shown = FinalizerFacts {
        finalizer: "example.com/cleanup".to_string(),
        known: None,
        others: 0,
    };
    let refused = send_removal(&server, &widget_object(), &shown)
        .await
        .expect_err("refused");
    assert_eq!(
        (refused.code, refused.status),
        (Code::WriteForbidden, Some(403))
    );
}
