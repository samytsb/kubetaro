//! When the versions of a Deployment are read, without a thread and without a cluster.

use std::cell::RefCell;

use kd_api::resources::{GenericRow, KindList, ResourceId};
use kd_api::rollout::RolloutRevision;
use kd_api::rows::Severity;
use kd_api::usage::Meters;
use kd_api::view::ViewMarks;
use kd_api::{Kind, UnixMillis};
use kd_core::engine::EngineChannels;
use kd_core::kinds::builtin_kinds;

use super::*;

const NOW: UnixMillis = 1_800_000_000_000;

fn key(plural: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", plural)),
        "payments",
        name,
    )
}

fn kinds() -> KindHost {
    let list = KindList {
        kinds: builtin_kinds(),
        discovered_at: Some(NOW),
        failure: None,
        namespaces: None,
    };
    KindHost::new(&EngineChannels::new(8), list, true)
}

struct Sink(RefCell<Vec<Event>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        self.0.borrow_mut().push(message.body);
        None
    }
}

/// The states sent, each of the Deployment `api`.
fn sent(host: &mut RolloutHost) -> Vec<RolloutState> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    sink.0
        .take()
        .into_iter()
        .map(|event| match event {
            Event::RolloutUpdated { deployment, state } => {
                assert_eq!(deployment, key("deployments", "api"));
                state
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

fn read_id(task: Option<RolloutTask>) -> u64 {
    match task {
        Some(RolloutTask::Read { id, deployment }) => {
            assert_eq!(
                (deployment.plural.as_str(), deployment.name.as_str()),
                ("deployments", "api")
            );
            id
        }
        other => panic!("{other:?}"),
    }
}

fn history() -> RolloutHistory {
    RolloutHistory {
        uid: "uid".to_string(),
        revisions: vec![RolloutRevision::default()],
        ..RolloutHistory::default()
    }
}

fn answer(host: &mut RolloutHost, id: u64) {
    host.apply(RolloutInput {
        id,
        result: Ok(history()),
    });
}

fn upsert(name: &str) -> KindFeed {
    KindFeed::Upsert(Box::new(GenericRow {
        key: key("deployments", name),
        uid: None,
        resource_version: None,
        cells: Vec::new(),
        primary_cells: 0,
        created_at: None,
        deleting_at: None,
        severity: Severity::Unknown,
        marks: ViewMarks::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Meters::default(),
        deleted: false,
    }))
}

#[test]
fn the_versions_are_read_when_a_deployment_opens_and_when_its_row_changes() {
    let kinds = kinds();
    let api = key("deployments", "api");
    let mut host = RolloutHost::new();
    // Another kind has no versions here.
    assert_eq!(host.navigated(Some(&key("statefulsets", "db"))), None);
    assert_eq!(host.tick(NOW, true, &kinds), None);
    assert_eq!(host.navigated(Some(&api)), None);
    assert_eq!(sent(&mut host), [RolloutState::Reading]);
    let id = read_id(host.tick(NOW, true, &kinds));
    // One read at a time.
    host.kind_feed(&upsert("api"));
    assert_eq!(host.tick(NOW + READ_INTERVAL_MS, true, &kinds), None);
    answer(&mut host, id);
    assert_eq!(sent(&mut host), [RolloutState::Read { history: history() }]);
    // The row changed during the read: again, but not before the interval.
    let id = read_id(host.tick(NOW + READ_INTERVAL_MS, true, &kinds));
    answer(&mut host, id);
    host.kind_feed(&upsert("api"));
    let next = NOW + READ_INTERVAL_MS;
    assert_eq!(host.tick(next + READ_INTERVAL_MS - 1, true, &kinds), None);
    answer_of(&mut host, next + READ_INTERVAL_MS, &kinds);
    // The row of another Deployment, or nothing new: no read.
    host.kind_feed(&upsert("web"));
    assert_eq!(host.tick(next + 10 * READ_INTERVAL_MS, true, &kinds), None);
}

fn answer_of(host: &mut RolloutHost, now: UnixMillis, kinds: &KindHost) {
    let id = read_id(host.tick(now, true, kinds));
    answer(host, id);
}

#[test]
fn a_confirmed_action_reads_them_again_once_the_controller_had_time() {
    let kinds = kinds();
    let mut host = RolloutHost::new();
    host.navigated(Some(&key("deployments", "api")));
    answer_of(&mut host, NOW, &kinds);
    let later = NOW + 60_000;
    host.acted(later);
    assert_eq!(host.tick(later + SETTLE_MS - 1, true, &kinds), None);
    answer_of(&mut host, later + SETTLE_MS, &kinds);
}

#[test]
fn a_clock_set_back_does_not_hold_the_next_read() {
    let kinds = kinds();
    let mut host = RolloutHost::new();
    host.navigated(Some(&key("deployments", "api")));
    answer_of(&mut host, NOW, &kinds);
    host.kind_feed(&upsert("api"));
    answer_of(&mut host, NOW - 3_600_000, &kinds);
}

#[test]
fn leaving_the_deployment_cancels_its_read_and_drops_its_answer() {
    let kinds = kinds();
    let mut host = RolloutHost::new();
    host.navigated(Some(&key("deployments", "api")));
    let id = read_id(host.tick(NOW, true, &kinds));
    sent(&mut host);
    assert_eq!(host.navigated(None), Some(RolloutTask::Cancel));
    answer(&mut host, id);
    assert!(sent(&mut host).is_empty());
    assert_eq!(host.tick(NOW + 60_000, true, &kinds), None);
}

#[test]
fn offline_nothing_is_read_and_a_new_session_reads_again() {
    let kinds = kinds();
    let mut host = RolloutHost::new();
    host.navigated(Some(&key("deployments", "api")));
    assert_eq!(host.tick(NOW, false, &kinds), None);
    let lost = read_id(host.tick(NOW, true, &kinds));
    host.session_ended();
    answer(&mut host, lost);
    // The answer of the session that ended says nothing; what is on screen stays.
    assert_eq!(sent(&mut host), [RolloutState::Reading]);
    let id = read_id(host.tick(NOW + READ_INTERVAL_MS, true, &kinds));
    assert_ne!(id, lost);
    host.apply(RolloutInput {
        id,
        result: Err((Code::WriteForbidden, Params::new())),
    });
    assert_eq!(
        sent(&mut host),
        [RolloutState::Failed {
            code: Code::WriteForbidden,
            params: Params::new()
        }]
    );
}

fn lost(id: u64) -> RolloutInput {
    RolloutInput {
        id,
        result: Err((Code::WatchUnreachable, Params::new())),
    }
}

#[test]
fn versions_that_the_network_cuts_stay_and_are_read_again() {
    let kinds = kinds();
    let api = key("deployments", "api");
    let mut host = RolloutHost::new();
    host.navigated(Some(&api));
    sent(&mut host);
    // The first reading: it is said, and read again.
    let id = read_id(host.tick(NOW, true, &kinds));
    host.cut(lost(id), NOW);
    assert!(matches!(
        sent(&mut host).as_slice(),
        [RolloutState::Failed { .. }]
    ));
    assert!(host.holds(), "it waits for the network");
    assert_eq!(host.tick(NOW + READ_INTERVAL_MS, true, &kinds), None);
    let mut now = NOW + AGAIN_MS;
    let id = read_id(host.tick(now, true, &kinds));
    answer(&mut host, id);
    assert_eq!(sent(&mut host), [RolloutState::Read { history: history() }]);

    host.kind_feed(&upsert("api"));
    now += READ_INTERVAL_MS;
    let id = read_id(host.tick(now, true, &kinds));
    host.cut(lost(id), now);
    assert_eq!(sent(&mut host), [], "the versions stay");
    assert!(host.tick(now + AGAIN_MS, true, &kinds).is_some());
}
