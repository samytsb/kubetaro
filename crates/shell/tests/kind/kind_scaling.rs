//! Why a workload does not get its Pods, on a real cluster: an autoscaler whose metric nobody
//! serves, one at its maximum, one that has nothing to scale, what the admission of a Pod
//! refuses, and a Pod no Node has room for. What the controllers and the scheduler write is
//! what the app reads: these tests see it as it is written.
//!
//! No Karpenter and no cluster-autoscaler: they ask a cloud for machines, and kind has none.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=metrics` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh metrics` (see `kind_support`).

use crate::kind_support::drive::{
    LONG, Session, apply, deployment, field, namespace, until, wants,
};
use crate::kind_support::{kubectl, pod};
use kd_api::scaling::{
    BlockGravity, BlockKind, NewNodes, NodeCause, QuotaLine, Refusal, Scaling, ScalingBlock, Step,
    StepState, Verdict, autoscalers,
};
use kd_api::{Kind, ObjectKey, ResourceId};
use serde_json::{Value, json};

/// A Deployment whose Pods run `command` with these resources.
fn workload(ns: &str, name: &str, replicas: u32, command: &str, resources: &Value) {
    let deployment = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": name, "namespace": ns},
        "spec": {
            "replicas": replicas,
            "selector": {"matchLabels": {"app": name}},
            "template": {
                "metadata": {"labels": {"app": name}},
                "spec": {
                    "terminationGracePeriodSeconds": 0,
                    "containers": [{
                        "name": "main",
                        "image": "__IMAGE__",
                        "command": ["sh", "-c", command],
                        "resources": resources,
                    }],
                },
            },
        },
    });
    apply(&deployment.to_string());
}

const SLEEPS: &str = "sleep 86400";

/// An autoscaler of the Deployment `name`, with its name.
fn autoscaler(ns: &str, name: &str, maximum: u32, metric: &Value) -> ObjectKey {
    let autoscaler = json!({
        "apiVersion": "autoscaling/v2",
        "kind": "HorizontalPodAutoscaler",
        "metadata": {"name": name, "namespace": ns},
        "spec": {
            "minReplicas": 1,
            "maxReplicas": maximum,
            "scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": name},
            "metrics": [metric],
        },
    });
    apply(&autoscaler.to_string());
    ObjectKey::namespaced(Kind::Resource(autoscalers()), ns, name)
}

/// Half of the CPU the Pods ask for.
fn half_of_the_cpu() -> Value {
    json!({
        "type": "Resource",
        "resource": {"name": "cpu", "target": {"type": "Utilization", "averageUtilization": 50}},
    })
}

fn cause(scaling: &Scaling) -> &ScalingBlock {
    scaling.cause().expect("a cause")
}

/// The road of `key`, once something of `step` is proven to block it.
fn blocked(session: &mut Session, key: &ObjectKey, step: Step) -> Box<Scaling> {
    let what = format!("what blocks {} at {step:?}", key.name);
    let scaling = session.scaling(key, &what, |scaling| {
        let cause = scaling.cause();
        cause.is_some_and(|cause| cause.step == step && cause.certain)
    });
    assert_eq!(scaling.verdict, Verdict::Blocked);
    assert_eq!(scaling.step(step), Some(StepState::Blocks), "{scaling:#?}");
    assert!(scaling.unread.is_empty(), "{:#?}", scaling.unread);
    scaling
}

#[test]
fn an_autoscaler_says_which_step_stops_it() {
    let test = "an_autoscaler_says_which_step_stops_it";
    if !wants(test, "metrics") {
        return;
    }
    let ns = "kd-it-autoscalers";
    namespace(ns);
    let small = json!({"requests": {"cpu": "20m"}, "limits": {"cpu": "100m"}});
    workload(ns, "queue", 1, SLEEPS, &small);
    let external = json!({
        "type": "External",
        "external": {
            "metric": {"name": "orders_waiting"},
            "target": {"type": "AverageValue", "averageValue": "5"},
        },
    });
    let queue = autoscaler(ns, "queue", 5, &external);
    // Its loop takes the 100 millicores of its limit, five times what it asks for.
    workload(ns, "busy", 1, "while :; do :; done", &small);
    let busy = autoscaler(ns, "busy", 2, &half_of_the_cpu());
    workload(ns, "silent", 1, SLEEPS, &json!({}));
    let silent = autoscaler(ns, "silent", 5, &half_of_the_cpu());
    workload(ns, "off", 0, SLEEPS, &small);
    let off = autoscaler(ns, "off", 5, &half_of_the_cpu());
    let orphan = autoscaler(ns, "orphan", 5, &half_of_the_cpu());

    let mut session = Session::start();

    // Nobody serves the metric: no such API in the cluster.
    let scaling = blocked(&mut session, &queue, Step::Metric);
    let found = cause(&scaling);
    let api = BlockKind::MetricsApi {
        api: "v1beta1.external.metrics.k8s.io".to_string(),
        exists: false,
    };
    assert_eq!(found.what, api);
    assert_eq!(found.gravity, BlockGravity::Broken);
    assert!(found.said.is_some());
    // The workload it drives says the same.
    let scaling = blocked(&mut session, &deployment(ns, "queue"), Step::Metric);
    assert_eq!(cause(&scaling).what, api);
    let hop = scaling.autoscaler.as_ref().expect("its autoscaler");
    assert_eq!(hop.key, queue);

    // At its maximum: a limit somebody set, with the Pods it would have without it.
    until("the maximum is reached", LONG, || {
        let replicas = field(ns, "deployment/busy", "{.spec.replicas}");
        (replicas == "2").then_some(())
    });
    let scaling = blocked(&mut session, &busy, Step::Bounds);
    let found = cause(&scaling);
    let BlockKind::AtMaximum { maximum: 2, wants } = found.what else {
        panic!("{scaling:#?}");
    };
    assert!(wants.is_some_and(|wants| wants > 2), "{scaling:#?}");
    assert_eq!(found.gravity, BlockGravity::Limit);

    // A percentage of nothing: its container asks for no CPU. The cluster says so once it
    // measures the Pod; before that, only that it has no measure.
    session.scaling(&silent, "the request that is missing", |scaling| {
        let what = scaling.cause().map(|cause| &cause.what);
        matches!(what, Some(BlockKind::RequestMissing { .. }))
    });
    let scaling = blocked(&mut session, &silent, Step::Metric);
    let BlockKind::RequestMissing {
        resource,
        container,
        pod,
    } = &cause(&scaling).what
    else {
        panic!("{scaling:#?}");
    };
    assert_eq!((resource.as_str(), container.as_str()), ("cpu", "main"));
    let named = pod.as_deref().expect("the Pod it names");
    assert!(named.starts_with("silent-"), "{named}");

    // Turned off by its 0 replicas, and one whose Deployment does not exist.
    let scaling = blocked(&mut session, &off, Step::Target);
    assert_eq!(cause(&scaling).what, BlockKind::TurnedOff);
    assert_eq!(cause(&scaling).gravity, BlockGravity::Choice);
    let scaling = blocked(&mut session, &orphan, Step::Target);
    assert_eq!(cause(&scaling).what, BlockKind::TargetMissing);
    session.end(&[]);
}

/// Makes the Namespace `ns` with `labels` and what is in `objects`, then a Deployment of three
/// Pods in it. What the cluster says when it refuses to create one.
fn refused(
    session: &mut Session,
    ns: &str,
    labels: &Value,
    objects: &[Value],
    resources: &Value,
) -> (Refusal, String) {
    let namespace = json!({
        "apiVersion": "v1",
        "kind": "Namespace",
        "metadata": {"name": ns, "labels": labels},
    });
    apply(&namespace.to_string());
    for object in objects {
        let mut object = object.clone();
        object["metadata"]["namespace"] = json!(ns);
        apply(&object.to_string());
    }
    workload(ns, "api", 3, SLEEPS, resources);
    let api = deployment(ns, "api");
    let scaling = blocked(session, &api, Step::Create);
    let found = cause(&scaling);
    assert_eq!(found.gravity, BlockGravity::Broken);
    let BlockKind::CreationRefused { refusal } = &found.what else {
        panic!("{scaling:#?}");
    };
    let said = found.said.as_ref().expect("what the cluster says");
    (refusal.clone(), format!("{said:?}"))
}

#[test]
fn a_pod_the_cluster_refuses_says_why() {
    let test = "a_pod_the_cluster_refuses_says_why";
    if !wants(test, "metrics") {
        return;
    }
    let quota = |hard: Value| {
        json!({
            "apiVersion": "v1",
            "kind": "ResourceQuota",
            "metadata": {"name": "team"},
            "spec": {"hard": hard},
        })
    };
    let none = json!({});
    let mut session = Session::start();
    // The road of a Deployment is read again when its row changes.
    session.open_kind(ResourceId::of("apps", "deployments"));

    // Room for one Pod out of three.
    let (refusal, _) = refused(
        &mut session,
        "kd-it-quota",
        &none,
        &[quota(json!({"pods": "1", "requests.cpu": "1"}))],
        &json!({"requests": {"cpu": "10m"}}),
    );
    let used_up = Refusal::Quota {
        quota: "team".to_string(),
        lines: vec![QuotaLine {
            resource: "pods".to_string(),
            requested: "1".to_string(),
            used: "1".to_string(),
            limited: "1".to_string(),
        }],
    };
    assert_eq!(refusal, used_up);

    // A quota on a resource the containers say nothing of.
    let (refusal, _) = refused(
        &mut session,
        "kd-it-quota-needs",
        &none,
        &[quota(json!({"limits.cpu": "1", "limits.memory": "1Gi"}))],
        &none,
    );
    let needs = Refusal::QuotaNeeds {
        quota: "team".to_string(),
        fields: vec!["limits.cpu".to_string(), "limits.memory".to_string()],
    };
    assert_eq!(refusal, needs);

    // More than a LimitRange allows.
    let range = json!({
        "apiVersion": "v1",
        "kind": "LimitRange",
        "metadata": {"name": "small"},
        "spec": {"limits": [{"type": "Container", "max": {"memory": "64Mi"}}]},
    });
    let (refusal, said) = refused(
        &mut session,
        "kd-it-limit-range",
        &none,
        &[range],
        &json!({"limits": {"memory": "128Mi"}}),
    );
    assert_eq!(refusal, Refusal::LimitRange, "{said}");

    let (refusal, said) = refused(
        &mut session,
        "kd-it-restricted",
        &json!({"pod-security.kubernetes.io/enforce": "restricted"}),
        &[],
        &none,
    );
    let level = Refusal::PodSecurity {
        level: "restricted".to_string(),
    };
    assert_eq!(refusal, level, "{said}");
    session.end(&[]);
}

#[test]
fn a_pod_without_room_says_what_is_short() {
    let test = "a_pod_without_room_says_what_is_short";
    if !wants(test, "metrics") {
        return;
    }
    let ns = "kd-it-room";
    namespace(ns);
    workload(ns, "huge", 2, SLEEPS, &json!({"requests": {"cpu": "1000"}}));
    let names = until("the two Pods", LONG, || {
        let path = "jsonpath={.items[*].metadata.name}";
        let found = kubectl(&["-n", ns, "get", "pods", "-o", path]);
        let names: Vec<String> = found.split_whitespace().map(str::to_string).collect();
        (names.len() == 2).then_some(names)
    });
    let mut session = Session::start();
    for key in [deployment(ns, "huge"), pod(ns, &names[0])] {
        let scaling = blocked(&mut session, &key, Step::Room);
        let waiting = if key.kind == Kind::Pod { 1 } else { 2 };
        assert_eq!(cause(&scaling).what, BlockKind::NoRoom { pods: waiting });
        let room = scaling.room.as_ref().expect("the room");
        assert_eq!(room.count, waiting);
        assert_eq!(room.nodes, Some(1), "the node of the cluster");
        let reasons: Vec<_> = room
            .reasons
            .iter()
            .map(|reason| (reason.why, reason.count))
            .collect();
        assert_eq!(reasons, [(NodeCause::Cpu, Some(1))], "{:?}", room.message);
        assert!(room.since.is_some());
        // Nothing adds a Node, and the app only says that it sees nothing that would.
        assert_eq!(room.new_nodes, NewNodes::NotSeen);
        assert!(room.groups.is_empty());
    }
    session.end(&[]);
}
