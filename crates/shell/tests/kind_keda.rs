//! KEDA on the road of a scale-up: a trigger whose server does not answer, one whose
//! connection string is wrong, the fallback that follows, a pause, and one that sees nothing
//! to do. The connection strings are shown nowhere.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=keda` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh keda` (see `kind_support`).

mod kind_support;

use kd_api::scaling::{
    BlockGravity, BlockKind, KedaPause, Scaling, Step, StepState, Verdict, scaled_jobs,
    scaled_objects,
};
use kd_api::{Kind, ObjectKey};
use kind_support::drive::{Session, apply, deployment, namespace, wants};
use serde_json::{Value, json};

/// Passwords somebody typed in a trigger: KEDA writes the addresses in its messages.
const PROMETHEUS_WITNESS: &str = "kd-it-witness-keda-prometheus-61c2";
const RABBITMQ_WITNESS: &str = "kd-it-witness-keda-rabbitmq-9e07";

const NS: &str = "kd-it-keda";

/// The spec of the Pods of the tests.
fn sleeper() -> Value {
    json!({
        "terminationGracePeriodSeconds": 0,
        "containers": [{
            "name": "main",
            "image": "__IMAGE__",
            "command": ["sleep", "86400"],
        }],
    })
}

/// A Deployment `name` and its ScaledObject: `trigger`, and what `more` adds to its spec.
fn scaled(name: &str, trigger: &Value, more: &Value, annotations: &Value) -> ObjectKey {
    let workload = json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": {"name": name, "namespace": NS},
        "spec": {
            "replicas": 1,
            "selector": {"matchLabels": {"app": name}},
            "template": {"metadata": {"labels": {"app": name}}, "spec": sleeper()},
        },
    });
    apply(&workload.to_string());
    let mut object = json!({
        "apiVersion": "keda.sh/v1alpha1",
        "kind": "ScaledObject",
        "metadata": {"name": name, "namespace": NS, "annotations": annotations},
        "spec": {
            "scaleTargetRef": {"name": name},
            "pollingInterval": 5,
            "cooldownPeriod": 5,
            "maxReplicaCount": 4,
            "triggers": [trigger],
        },
    });
    for (field, value) in more.as_object().expect("fields") {
        object["spec"][field] = value.clone();
    }
    apply(&object.to_string());
    ObjectKey::namespaced(Kind::Resource(scaled_objects()), NS, name)
}

/// A trigger that asks a Prometheus nobody runs.
fn no_server() -> Value {
    json!({
        "type": "prometheus",
        "name": "orders",
        "metadata": {
            "serverAddress": format!(
                "http://reader:{PROMETHEUS_WITNESS}@nowhere.{NS}.svc:9090"
            ),
            "query": "sum(orders_waiting)",
            "threshold": "5",
        },
    })
}

/// A trigger that is true one minute each year.
fn new_year() -> Value {
    json!({
        "type": "cron",
        "metadata": {
            "timezone": "Etc/UTC",
            "start": "0 0 1 1 *",
            "end": "1 0 1 1 *",
            "desiredReplicas": "3",
        },
    })
}

fn has(scaling: &Scaling, wanted: impl Fn(&BlockKind) -> bool) -> bool {
    scaling.blocks.iter().any(|block| wanted(&block.what))
}

#[test]
fn the_triggers_of_keda_say_what_stops_them() {
    let test = "the_triggers_of_keda_say_what_stops_them";
    if !wants(test, "keda") {
        return;
    }
    namespace(NS);
    let none = json!({});
    let silent = scaled("silent", &no_server(), &none, &none);
    let fallback = json!({"fallback": {"failureThreshold": 2, "replicas": 2}});
    let held = scaled("held", &no_server(), &fallback, &none);
    let rabbitmq = json!({
        "type": "rabbitmq",
        "metadata": {
            "host": format!("amqp://reader:{RABBITMQ_WITNESS}@nowhere.{NS}.svc:5672/orders"),
            "queueName": "orders",
            "mode": "QueueLength",
            "value": "5",
        },
    });
    let closed = scaled("closed", &rabbitmq, &none, &none);
    let pause = json!({"autoscaling.keda.sh/paused-replicas": "1"});
    let paused = scaled("paused", &new_year(), &none, &pause);
    let idle = scaled("idle", &new_year(), &none, &none);

    let mut session = Session::start();

    // Its server does not answer: the trigger is named. KEDA counts its failures only where a
    // fallback waits for them.
    for key in [silent, deployment(NS, "silent")] {
        let scaling = session.scaling(&key, "the trigger that fails", |scaling| {
            scaling.cause().is_some_and(|cause| {
                cause.certain && matches!(cause.what, BlockKind::TriggersFail { .. })
            })
        });
        assert_eq!(scaling.verdict, Verdict::Blocked);
        assert_eq!(scaling.step(Step::Keda), Some(StepState::Blocks));
        let cause = scaling.cause().expect("a cause");
        assert_eq!(cause.what, BlockKind::TriggersFail { indexes: vec![0] });
        assert_eq!(cause.gravity, BlockGravity::Broken);
        assert!(cause.said.is_some());
        let keda = scaling.keda.as_ref().expect("the ScaledObject");
        assert_eq!(keda.ready, Some(false));
        let [trigger] = keda.triggers.as_slice() else {
            panic!("{keda:#?}");
        };
        assert_eq!(trigger.kind, "prometheus");
        assert_eq!(trigger.name.as_deref(), Some("orders"));
        assert_eq!(trigger.failures, None);
        // The autoscaler fails for the same reason: said once.
        assert!(!has(&scaling, |what| matches!(
            what,
            BlockKind::MetricsApi { .. } | BlockKind::MetricUnread { .. }
        )));
    }

    // It failed too often: KEDA holds the number of Pods set for that case.
    let scaling = session.scaling(&held, "the fallback", |scaling| {
        has(scaling, |what| {
            matches!(what, BlockKind::KedaFallback { .. })
        })
    });
    let fallback = BlockKind::KedaFallback { replicas: Some(2) };
    assert!(has(&scaling, |what| *what == fallback), "{scaling:#?}");
    let keda = scaling.keda.as_ref().expect("the ScaledObject");
    assert!(keda.fallback);
    let failures = keda.triggers.first().and_then(|trigger| trigger.failures);
    assert!(failures.is_some_and(|failures| failures > 0), "{keda:#?}");

    // It does not even open its connection.
    let scaling = session.scaling(&closed, "the connection that fails", |scaling| {
        scaling
            .cause()
            .is_some_and(|cause| cause.step == Step::Keda && cause.certain)
    });
    let cause = scaling.cause().expect("a cause");
    assert!(
        matches!(
            cause.what,
            BlockKind::KedaNotReady | BlockKind::TriggersFail { .. }
        ),
        "{scaling:#?}"
    );
    assert!(cause.said.is_some());

    // Somebody paused it: not a problem.
    let scaling = session.scaling(&paused, "the pause", |scaling| {
        scaling
            .keda
            .as_ref()
            .is_some_and(|keda| keda.paused == Some(KedaPause::Whole { replicas: Some(1) }))
    });
    let cause = scaling.cause().expect("a cause");
    assert_eq!(cause.what, BlockKind::KedaPaused { replicas: Some(1) });
    assert_eq!(cause.gravity, BlockGravity::Choice);

    // Nothing to do until the new year: at its lowest, and that is all right.
    let scaling = session.scaling(&idle, "nothing to do", |scaling| {
        scaling.verdict == Verdict::Idle
    });
    assert!(scaling.blocks.is_empty(), "{scaling:#?}");
    let keda = scaling.keda.as_ref().expect("the ScaledObject");
    assert_eq!((keda.ready, keda.active), (Some(true), Some(false)));

    session.end(&[PROMETHEUS_WITNESS, RABBITMQ_WITNESS]);
}

#[test]
fn a_scaled_job_says_that_its_trigger_fails() {
    let test = "a_scaled_job_says_that_its_trigger_fails";
    if !wants(test, "keda") {
        return;
    }
    let ns = "kd-it-keda-jobs";
    namespace(ns);
    let job = json!({
        "apiVersion": "keda.sh/v1alpha1",
        "kind": "ScaledJob",
        "metadata": {"name": "orders", "namespace": ns},
        "spec": {
            "pollingInterval": 5,
            "jobTargetRef": {"template": {"spec": {
                "restartPolicy": "Never",
                "containers": sleeper()["containers"],
            }}},
            "triggers": [no_server()],
        },
    });
    apply(&job.to_string());
    let orders = ObjectKey::namespaced(Kind::Resource(scaled_jobs()), ns, "orders");
    let mut session = Session::start();
    let scaling = session.scaling(&orders, "the trigger that fails", |scaling| {
        scaling
            .cause()
            .is_some_and(|cause| cause.step == Step::Keda && cause.certain)
    });
    let cause = scaling.cause().expect("a cause");
    assert_eq!(cause.gravity, BlockGravity::Broken);
    assert!(cause.said.is_some());
    assert!(scaling.autoscaler.is_none() && scaling.target.is_none());
    session.end(&[PROMETHEUS_WITNESS]);
}
