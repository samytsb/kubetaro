//! The page "Who can talk to whom" over the in-process fake cluster: the policies of the two
//! namespaces when it asks something and nothing before, only `GET`s, and nothing to a Pod.

use http::Method;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::talk::{TalkAnswer, TalkEnd, TalkPass, TalkQuery, TalkReport};
use kd_api::{Command, Event, Kind, ObjectKey};
use kd_core::live::fake::{FakeResponse, RouteMatch};
use serde_json::json;

use super::protected_tests::{CONTEXT, capture_turn, next_matching, send};
use super::tests::{Fixture, dataset_pods, pods_cluster, start_live, wait_live};
use crate::live::LiveHost;

const POLICIES: &str = "/apis/networking.k8s.io/v1/namespaces/shop/networkpolicies";

/// The next report that waits for nothing.
fn read(host: &LiveHost) -> TalkReport {
    let event = next_matching(
        host,
        &mut Vec::new(),
        |event| matches!(event, Event::TalkUpdated { report } if !report.reading),
    );
    match event {
        Event::TalkUpdated { report } => *report,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_page_reads_the_policies_of_the_two_ends() {
    // Not while another test counts the log lines of its requests.
    let _turn = capture_turn();
    let mut pods = dataset_pods(2);
    for (pod, name) in pods.iter_mut().zip(["web", "api"]) {
        pod["metadata"]["namespace"] = json!("shop");
        pod["metadata"]["name"] = json!(name);
        pod["metadata"]["labels"] = json!({"app": name});
        pod["metadata"]["ownerReferences"] = json!([]);
    }
    let server = pods_cluster("jane", &pods);
    let policy = json!({
        "metadata": {"namespace": "shop", "name": "api"},
        "spec": {
            "podSelector": {"matchLabels": {"app": "api"}},
            "ingress": [{"from": [{"podSelector": {"matchLabels": {"app": "web"}}}]}],
        },
    });
    let list = json!({"kind": "List", "metadata": {}, "items": [policy]});
    server.always(
        RouteMatch::get(POLICIES).query("limit", "500"),
        FakeResponse::json(200, &list.to_string()),
    );
    let own = json!({"kind": "Namespace", "metadata": {"name": "shop"}});
    server.always(
        RouteMatch::get("/api/v1/namespaces/shop"),
        FakeResponse::json(200, &own.to_string()),
    );
    for pod in &pods {
        let mut pod = pod.clone();
        pod["kind"] = json!("Pod");
        let name = pod["metadata"]["name"].as_str().unwrap_or_default();
        let path = format!("/api/v1/namespaces/shop/pods/{name}");
        server.always(
            RouteMatch::get(&path),
            FakeResponse::json(200, &pod.to_string()),
        );
    }
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    assert!(server.requests_to(POLICIES).is_empty());

    let end = |name: &str| {
        Some(TalkEnd::Object {
            key: ObjectKey::namespaced(Kind::Pod, "shop", name),
        })
    };
    let ask = |from: &str, to: &str| {
        let query = TalkQuery::Between {
            from: end(from),
            to: end(to),
            port: None,
        };
        send(&host, Command::AskTalk { query });
        read(&host)
    };
    let passes = |report: &TalkReport| match &report.answer {
        Some(TalkAnswer::Between(between)) => between.passes,
        other => panic!("{other:?}"),
    };
    assert_eq!(passes(&ask("web", "api")), TalkPass::All);
    // The other way: the same policies answer.
    assert_eq!(passes(&ask("api", "web")), TalkPass::All);
    assert_eq!(server.requests_to(POLICIES).len(), 1);

    send(&host, Command::LeaveTalk);
    for sent in server.requests() {
        // Who am I is a POST, and the only one.
        assert!(
            sent.method == Method::GET || sent.path.contains("selfsubject"),
            "{sent:?}"
        );
        assert!(!sent.path.contains("/proxy"), "{sent:?}");
    }
}

#[test]
fn a_refused_list_says_which_right_misses() {
    let _turn = capture_turn();
    let server = pods_cluster("jane", &dataset_pods(1));
    server.always(
        RouteMatch::get(POLICIES),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    server.always(
        RouteMatch::get("/api/v1/namespaces/shop"),
        FakeResponse::kube_status(403, "Forbidden", "no"),
    );
    let fixture = Fixture::new();
    let host = start_live(fixture.config(Some(CONTEXT)), &server);
    wait_live(&host, |status| status.connection.identity.is_confirmed());
    let gone = ObjectKey::namespaced(Kind::Pod, "shop", "gone");
    let query = TalkQuery::Around {
        who: Some(TalkEnd::Object { key: gone }),
    };
    send(&host, Command::AskTalk { query });
    let report = read(&host);
    let gap = report.gaps.first().expect("a gap");
    let refused = ChainRead::Forbidden {
        verb: "list".to_string(),
        resource: "networkpolicies.networking.k8s.io".to_string(),
    };
    assert_eq!(
        (gap.namespace.as_deref(), &gap.read),
        (Some("shop"), &refused)
    );
}
