//! An object that does not go, from its detail to the cluster, over the in-process fake
//! cluster: opening the detail says what keeps it with `GET`s only, and the two actions of
//! that page send one request each, after the button of their popup.

use std::time::{Duration, Instant};

use http::Method;
use kd_api::deletion::{BlockKind, Deletion, DeletionState, FinalizerFacts, KnownFinalizer};
use kd_api::protected::{DeleteConsequence, ProtectedAction};
use kd_api::{Code, Command, Event, EventMessage, Kind, KindList, ObjectKey, ResourceId};
use kd_core::decode_meta::METADATA_OBJECT_MEDIA_TYPE;
use kd_core::engine::{Engine, EngineChannels, EngineConfig};
use kd_core::kinds::builtin_kinds;
use kd_core::live::fake::{FakeApiServer, FakeResponse, RouteMatch};
use kd_core::model::Delta;
use serde_json::{Value, json};

use super::delete_target::resolve_forced;
use super::protected_tests::{
    CONTEXT, ask, capture_turn, is_protected_answer, next_matching, press, send, writes,
};
use super::tests::{
    Fixture, dataset_pods, fake_server_with, pods_cluster, serve, serve_events, start_live,
    wait_live,
};
use crate::deletion::ForcedPod;
use crate::kinds::KindHost;
use crate::live::LiveHost;

const UID: &str = "0b7c1d4e-0000-4000-8000-0000000000a1";
const APPLICATION: &str = "/apis/argoproj.io/v1alpha1/namespaces/argocd/applications/shop";
const RESOURCES: &str = "resources-finalizer.argocd.argoproj.io";

fn shop() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("argoproj.io", "applications")),
        "argocd",
        "shop",
    )
}

/// An Application deleted long ago, and what Argo CD left of it.
fn application(kind: &str) -> FakeResponse {
    let object = json!({"apiVersion": "argoproj.io/v1alpha1", "kind": kind,
        "metadata": {"name": "shop", "namespace": "argocd", "uid": UID, "resourceVersion": "31",
            "creationTimestamp": "2020-01-01T08:00:00Z",
            "deletionTimestamp": "2020-01-02T08:00:00Z", "deletionGracePeriodSeconds": 0,
            "finalizers": [RESOURCES, "example.com/cleanup"]}});
    FakeResponse::json(200, &object.to_string())
}

/// Opens the detail of `key` and waits for what keeps it.
fn opened(host: &LiveHost, seen: &mut Vec<EventMessage>, key: &ObjectKey) -> Deletion {
    send(host, Command::OpenDetail { key: key.clone() });
    let read = next_matching(host, seen, |event| {
        matches!(
            event,
            Event::DeletionUpdated {
                state: DeletionState::Read { .. },
                ..
            }
        )
    });
    match read {
        Event::DeletionUpdated {
            object,
            state: DeletionState::Read { deletion },
        } => {
            assert_eq!(object, *key);
            *deletion
        }
        other => panic!("{other:?}"),
    }
}

fn remove(finalizer: &str) -> ProtectedAction {
    ProtectedAction::RemoveFinalizer {
        object: shop(),
        finalizer: finalizer.to_string(),
    }
}

#[test]
fn one_finalizer_goes_after_the_button_of_its_popup() {
    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let server = fake_server_with("jane", true, true);
    serve(&server, "/api/v1/pods", "PodList", "v1", &[]);
    serve_events(&server, &[]);
    let metadata = RouteMatch::get(APPLICATION).accept(METADATA_OBJECT_MEDIA_TYPE);
    server.always(metadata, application("PartialObjectMetadata"));
    server.always(RouteMatch::get(APPLICATION), application("Application"));
    server.always(
        RouteMatch::new(Method::PATCH, APPLICATION),
        FakeResponse::json(200, "{}"),
    );
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    let kinds = host.kinds();
    let applications = ResourceId::of("argoproj.io", "applications");
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && kinds.load().get(applications).is_some()
    });
    let mut seen = Vec::new();
    // Nothing says on screen that the object is being deleted: nothing can be asked.
    send(
        &host,
        Command::RequestProtectedAction {
            action: remove(RESOURCES),
        },
    );
    let early = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(&early, Event::ActionUnavailable { code, .. }
            if *code == Code::ProtectedInvalidTarget),
        "{early:?}"
    );

    let deletion = opened(&host, &mut seen, &shop());
    let names: Vec<&str> = deletion
        .finalizers
        .iter()
        .map(|hop| hop.name.as_str())
        .collect();
    assert_eq!(names, [RESOURCES, "example.com/cleanup"]);
    assert!(deletion.stuck);
    assert!(writes(&server).is_empty(), "reading changes nothing");

    let first = ask(&host, &mut seen, &remove(RESOURCES));
    assert!(first.write.is_some_and(|facts| facts.finalizer.is_none()));
    let Event::ConfirmationRequired { request } =
        next_matching(&host, &mut seen, is_protected_answer)
    else {
        panic!("no second popup: {:?}", seen.last());
    };
    let facts = request
        .write
        .as_ref()
        .and_then(|facts| facts.finalizer.clone());
    assert_eq!(
        facts,
        Some(FinalizerFacts {
            finalizer: RESOURCES.to_string(),
            known: Some(KnownFinalizer::ArgoResources),
            others: 1,
        })
    );
    assert!(writes(&server).is_empty(), "nothing before the button");
    let answer = press(&host, &mut seen, request.request);
    assert!(matches!(answer, Event::WriteApplied { .. }), "{answer:?}");
    host.shutdown().expect("host stops");
    let sent = writes(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (&sent[0].method, sent[0].path.as_str()),
        (&Method::PATCH, APPLICATION)
    );
    let body: Value = serde_json::from_slice(&sent[0].body).expect("a JSON body");
    assert_eq!(
        body,
        json!({"metadata": {"uid": UID, "resourceVersion": "31",
            "finalizers": ["example.com/cleanup"]}})
    );
}

#[test]
fn a_pod_is_forced_only_when_its_node_does_not_answer() {
    let _turn = capture_turn();
    let mut pods = dataset_pods(2);
    for (pod, node) in pods.iter_mut().zip(["dead", "alive"]) {
        pod["metadata"]["name"] = json!(format!("on-{node}"));
        pod["metadata"]["namespace"] = json!("shop");
        pod["metadata"]["finalizers"] = json!([]);
        pod["metadata"]["deletionTimestamp"] = json!("2020-01-02T08:00:00Z");
        pod["metadata"]["deletionGracePeriodSeconds"] = json!(30);
        pod["spec"]["nodeName"] = json!(node);
        pod["status"]["phase"] = json!("Running");
    }
    let server = pods_cluster("jane", &pods);
    for (pod, ready) in pods.iter().zip(["Unknown", "True"]) {
        let name = pod["metadata"]["name"].as_str().expect("a name");
        let node = name.trim_start_matches("on-");
        let path = format!("/api/v1/namespaces/shop/pods/{name}");
        let mut whole = pod.clone();
        whole["kind"] = json!("Pod");
        server.always(
            RouteMatch::get(&path),
            FakeResponse::json(200, &whole.to_string()),
        );
        server.always(
            RouteMatch::new(Method::DELETE, &path),
            FakeResponse::json(200, "{}"),
        );
        let said = json!({"kind": "Node", "metadata": {"name": node}, "status": {"conditions": [
            {"type": "Ready", "status": ready, "reason": "NodeStatusUnknown",
                "message": "Kubelet stopped posting node status."}]}});
        server.always(
            RouteMatch::get(&format!("/api/v1/nodes/{node}")),
            FakeResponse::json(200, &said.to_string()),
        );
    }
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && host.pods().load().row_count() == 2
    });
    let mut seen = Vec::new();
    let key = |name: &str| ObjectKey::namespaced(Kind::Pod, "shop", name);
    let force = |name: &str| ProtectedAction::ForceDelete { object: key(name) };

    let alive = opened(&host, &mut seen, &key("on-alive"));
    assert!(!alive.can_force(), "{alive:?}");
    send(
        &host,
        Command::RequestProtectedAction {
            action: force("on-alive"),
        },
    );
    let refused = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(&refused, Event::ActionUnavailable { code, .. }
            if *code == Code::ProtectedInvalidTarget),
        "{refused:?}"
    );

    let dead = opened(&host, &mut seen, &key("on-dead"));
    assert!(
        matches!(
            dead.blocks.first().map(|block| &block.what),
            Some(BlockKind::NodeDown { .. })
        ),
        "{dead:?}"
    );
    let popup = ask(&host, &mut seen, &force("on-dead"));
    let forced = DeleteConsequence::Forced {
        node: "dead".to_string(),
    };
    let consequences = popup.delete.expect("what it does").consequences;
    assert_eq!(consequences.first(), Some(&forced));
    assert!(writes(&server).is_empty(), "nothing before the button");
    let answer = press(&host, &mut seen, popup.request);
    assert!(
        matches!(answer, Event::DeleteRequested { .. }),
        "{answer:?}"
    );
    host.shutdown().expect("host stops");
    let sent = writes(&server);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].path, "/api/v1/namespaces/shop/pods/on-dead");
    let body: Value = serde_json::from_slice(&sent[0].body).expect("a JSON body");
    assert_eq!(body["gracePeriodSeconds"], json!(0));
    assert_eq!(body["preconditions"]["uid"], pods[0]["metadata"]["uid"]);
}

const TAKEN: &str = "/api/v1/namespaces/shop/pods/postgres-0";

fn postgres() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "shop", "postgres-0")
}

/// `postgres-0` stuck on a Node that is dead, until the StatefulSet starts another one of
/// its name elsewhere, 4 seconds after the watch of the Pods began.
fn a_stuck_pod_then_its_replacement() -> FakeApiServer {
    let mut pods = dataset_pods(2);
    for (pod, (node, version)) in pods.iter_mut().zip([("dead", "101"), ("alive", "102")]) {
        pod["apiVersion"] = json!("v1");
        pod["metadata"]["resourceVersion"] = json!(version);
        pod["kind"] = json!("Pod");
        pod["metadata"]["name"] = json!("postgres-0");
        pod["metadata"]["namespace"] = json!("shop");
        pod["metadata"]["finalizers"] = json!([]);
        pod["spec"]["nodeName"] = json!(node);
        pod["status"]["phase"] = json!("Running");
    }
    let (mut stuck, new) = (pods[0].clone(), pods[1].clone());
    stuck["metadata"]["deletionTimestamp"] = json!("2020-01-02T08:00:00Z");
    stuck["metadata"]["deletionGracePeriodSeconds"] = json!(30);
    assert_ne!(stuck["metadata"]["uid"], new["metadata"]["uid"]);
    let server = pods_cluster("jane", std::slice::from_ref(&stuck));
    server.on(
        RouteMatch::get("/api/v1/pods").query("watch", "true"),
        FakeResponse::watch()
            .event_after(Duration::from_secs(4), "DELETED", &stuck.to_string())
            .event("ADDED", &new.to_string())
            .then_hang(),
    );
    // Read once while it is stuck; after that, the name is the one of the new Pod.
    server.on(
        RouteMatch::get(TAKEN),
        FakeResponse::json(200, &stuck.to_string()),
    );
    server.always(
        RouteMatch::get(TAKEN),
        FakeResponse::json(200, &new.to_string()),
    );
    server.always(
        RouteMatch::new(Method::DELETE, TAKEN),
        FakeResponse::json(200, "{}"),
    );
    let down = json!({"kind": "Node", "metadata": {"name": "dead"}, "status": {"conditions": [
        {"type": "Ready", "status": "Unknown", "reason": "NodeStatusUnknown",
            "message": "Kubelet stopped posting node status."}]}});
    server.always(
        RouteMatch::get("/api/v1/nodes/dead"),
        FakeResponse::json(200, &down.to_string()),
    );
    server
}

/// Waits until the list of the Pods has `postgres-0` on the Node `alive`.
fn replaced(host: &LiveHost) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let on_alive = || {
        let pods = host.pods().load();
        pods.window(0, pods.row_count())
            .any(|row| !row.deleted && row.node.as_deref() == Some("alive"))
    };
    while !on_alive() {
        let pods = host.pods().load();
        let rows: Vec<_> = pods.window(0, pods.row_count()).cloned().collect();
        assert!(
            Instant::now() < deadline,
            "the new Pod never came: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_pod_that_took_the_name_of_a_stuck_one_is_never_forced() {
    let _turn = capture_turn();
    let server = a_stuck_pod_then_its_replacement();
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && host.pods().load().row_count() == 1
    });
    let mut seen = Vec::new();
    let stuck = opened(&host, &mut seen, &postgres());
    assert!(stuck.can_force(), "{stuck:?}");

    replaced(&host);
    send(
        &host,
        Command::RequestProtectedAction {
            action: ProtectedAction::ForceDelete { object: postgres() },
        },
    );
    let answer = next_matching(&host, &mut seen, is_protected_answer);
    assert!(
        matches!(&answer, Event::ActionUnavailable { code, .. }
            if *code == Code::ProtectedInvalidTarget),
        "{answer:?}"
    );
    host.shutdown().expect("host stops");
    assert!(writes(&server).is_empty(), "{:?}", writes(&server));
}

#[test]
fn a_stuck_pod_is_read_again_as_soon_as_another_one_takes_its_name() {
    let _turn = capture_turn();
    let server = a_stuck_pod_then_its_replacement();
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| {
        status.connection.identity.is_confirmed() && host.pods().load().row_count() == 1
    });
    let mut seen = Vec::new();
    let stuck = opened(&host, &mut seen, &postgres());
    assert!(stuck.can_force(), "{stuck:?}");

    replaced(&host);
    let since = Instant::now();
    let mut states = Vec::new();
    while states.last() != Some(&DeletionState::Gone) {
        let said = next_matching(&host, &mut seen, |event| {
            matches!(event, Event::DeletionUpdated { .. })
        });
        if let Event::DeletionUpdated { state, .. } = said {
            states.push(state);
        }
    }
    // Its offers go first, then the cluster says that this Pod is not being deleted.
    assert_eq!(states, [DeletionState::Reading, DeletionState::Gone]);
    assert!(since.elapsed() < Duration::from_secs(5), "{since:?}");
    host.shutdown().expect("host stops");
    assert_eq!(server.requests_to(TAKEN).len(), 2);
}

/// The host refuses on its own what the page would still offer: between the change and the
/// next look at the open object.
#[test]
fn a_forced_delete_is_for_the_pod_that_was_read_and_for_no_other() {
    let read_uid = "00000000-0000-4001-8000-000000000001";
    let other_uid = "00000000-0000-4001-8000-000000000002";
    let at = 1_798_279_200_000;
    let channels = EngineChannels::new(256);
    let mut engine =
        Engine::with_channels(EngineConfig::default(), &channels, 1, at).expect("an engine");
    let served = KindList {
        kinds: builtin_kinds(),
        ..KindList::default()
    };
    let kinds = KindHost::new(&channels, served, true);
    let read = ForcedPod {
        uid: read_uid,
        node: "dead",
    };
    let mut seq = 0;
    let mut now_there = |engine: &mut Engine, op: &str, uid: &str, deleting: bool| {
        seq += 1;
        let mut pod = dataset_pods(1).remove(0);
        pod["metadata"]["name"] = json!("postgres-0");
        pod["metadata"]["namespace"] = json!("shop");
        pod["metadata"]["uid"] = json!(uid);
        if deleting {
            pod["metadata"]["deletionTimestamp"] = json!("2020-01-02T08:00:00Z");
        }
        let delta = json!({"seq": seq, "at_ms": at, "kind": Kind::Pod, "op": op, "object": pod});
        let delta: Delta = serde_json::from_str(&delta.to_string()).expect("a delta");
        engine.apply_delta(&delta, at);
    };
    let forced = |engine: &Engine, read| resolve_forced(engine, &kinds, &postgres(), read);
    let refused = |engine: &Engine, read| {
        matches!(forced(engine, read), Err((Code::ProtectedInvalidTarget, _)))
    };
    assert!(refused(&engine, Some(read)), "the app holds no such Pod");
    now_there(&mut engine, "applied", read_uid, true);
    assert!(refused(&engine, None), "nothing was read");
    let target = forced(&engine, Some(read)).expect("the Pod that was read");
    assert!(target.force);
    assert_eq!(target.uid, read_uid);
    for (uid, deleting) in [(other_uid, false), (other_uid, true), (read_uid, false)] {
        now_there(&mut engine, "applied", uid, deleting);
        assert!(refused(&engine, Some(read)), "{uid} deleting: {deleting}");
    }
    now_there(&mut engine, "deleted", read_uid, true);
    assert!(refused(&engine, Some(read)), "it went");
}
