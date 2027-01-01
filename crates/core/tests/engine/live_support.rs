//! Helpers shared by the tests that read or write objects on a fake API server: the Pods the app
//! already holds, the kinds of the cluster, and what the server was asked.

use http::Method;
use kd_api::resources::{KindCategory, ResourceId, ResourceKind};
use kd_api::{Freshness, Kind, Scope};
use kd_core::decode_pod::decode_pod;
use kd_core::kinds::engine_kind;
use kd_core::live::fake::{FakeApiServer, RecordedRequest};
use kd_core::model::{Interner, State};
use serde_json::Value;

/// The state that holds these Pods, their list as fresh as `freshness` says.
pub fn state_with(pods: &[Value], freshness: Freshness) -> State {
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

/// [`state_with`], the Pods being watched.
pub fn state(pods: &[Value]) -> State {
    state_with(pods, Freshness::Live)
}

/// A kind that the cluster serves.
pub fn kind(
    group: &str,
    version: &str,
    plural: &str,
    name: &str,
    namespaced: bool,
) -> ResourceKind {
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

/// The changes sent (not the reads).
pub fn changes(server: &FakeApiServer) -> Vec<RecordedRequest> {
    server
        .requests()
        .into_iter()
        .filter(|sent| sent.method != Method::GET)
        .collect()
}

/// The header `name` of a request.
pub fn header<'a>(sent: &'a RecordedRequest, name: &str) -> Option<&'a str> {
    sent.headers.get(name).and_then(|value| value.to_str().ok())
}
