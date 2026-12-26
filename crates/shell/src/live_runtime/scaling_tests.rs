//! The road of a scale-up, from the detail to the cluster, over the in-process fake cluster:
//! opening the detail of an autoscaler reads it, a step that is refused leaves the rest, and
//! nothing but `GET`s is sent.

use http::Method;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::scaling::{BlockKind, ScalingState, autoscalers};
use kd_api::{Command, Event, Kind, ObjectKey};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CONTEXT, capture_turn, next_matching, send};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};

const HPAS: &str = "/apis/autoscaling/v2/namespaces/shop/horizontalpodautoscalers";

#[test]
fn the_detail_of_an_autoscaler_says_that_it_is_at_its_maximum() {
    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let server = pods_cluster("jane", &dataset_pods(1));
    let hpa = json!({"apiVersion": "autoscaling/v2", "kind": "HorizontalPodAutoscaler",
        "metadata": {"name": "web", "namespace": "shop", "uid": "hpa-1"},
        "spec": {"scaleTargetRef": {"apiVersion": "apps/v1", "kind": "Deployment",
            "name": "web"}, "maxReplicas": 3, "metrics": []},
        "status": {"currentReplicas": 3, "desiredReplicas": 3, "conditions": [
            {"type": "ScalingLimited", "status": "True", "reason": "TooManyReplicas",
                "message": "the desired replica count is more than the maximum"}]}});
    for (path, response) in [
        (
            format!("{HPAS}/web"),
            FakeResponse::json(200, &hpa.to_string()),
        ),
        (
            HPAS.to_string(),
            FakeResponse::json(200, &json!({"metadata": {}, "items": [hpa]}).to_string()),
        ),
        (
            "/apis/apps/v1/namespaces/shop/deployments/web".to_string(),
            FakeResponse::kube_status(403, "Forbidden", "no"),
        ),
    ] {
        server.always(RouteMatch::get(&path), response);
    }
    let key = ObjectKey::namespaced(Kind::Resource(autoscalers()), "shop", "web");
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    send(&host, Command::OpenDetail { key: key.clone() });
    let read = next_matching(
        &host,
        &mut Vec::new(),
        |event| matches!(event, Event::ScalingUpdated { state, .. } if *state != ScalingState::Reading),
    );
    let Event::ScalingUpdated {
        object,
        state: ScalingState::Read { scaling },
    } = read
    else {
        panic!("{read:?}");
    };
    assert_eq!(object, key);
    host.shutdown().expect("host stops");
    assert!(matches!(
        scaling.blocks[0].what,
        BlockKind::AtMaximum { maximum: 3, .. }
    ));
    assert!(matches!(scaling.unread[..], [ChainRead::Forbidden { .. }]));
    for sent in server.requests() {
        // Who am I is a POST, and the only one.
        assert!(
            sent.method == Method::GET || sent.path.contains("selfsubject"),
            "{sent:?}"
        );
    }
}
