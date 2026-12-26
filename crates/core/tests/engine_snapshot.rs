//! Startup from the snapshot, then replay:
//! the first display reads only the snapshot and every scope is "cache" at the snapshot
//! time; a buffered relist then replaces the objects of its scope in one step and makes
//! it live.

mod common;
mod engine_support;

use std::path::Path;

use kd_api::{Command, CommandMessage, Event, Freshness, Kind, ObjectKey, Scope, UnixMillis};
use kd_core::engine::{ApplyOutcome, Engine, EngineConfig, UiHandles};
use kd_core::model::{Delta, DeltaOp};
use kd_core::store::SnapshotStore;

use engine_support::{INITIAL_POD_COUNT, S1_PODS, recorded_s1, session_end, session_start};

fn disk_engine(path: &Path, now: UnixMillis) -> (Engine, UiHandles) {
    let config = EngineConfig {
        store_path: Some(path.to_path_buf()),
        event_capacity: kd_core::engine::DEFAULT_EVENT_CAPACITY,
    };
    Engine::new(config, now).expect("engine with a store")
}

fn pods_scope() -> Scope {
    Scope {
        kind: Kind::Pod,
        namespace: None,
    }
}

/// Records the whole S1 session into a store file and returns the snapshot time.
fn record_session(path: &Path) -> UnixMillis {
    let (mut engine, _handles) = disk_engine(path, session_start());
    engine.replay(&recorded_s1());
    assert_eq!(engine.pending_store_changes(), 0);
    drop(engine);
    let store = SnapshotStore::open(path).expect("store file");
    let snapshot = store.load_state().expect("snapshot");
    let taken_at = snapshot.taken_at.expect("a snapshot time");
    assert!(taken_at > session_start() && taken_at <= session_end());
    taken_at
}

/// The Pod objects of the initial list of the session, except `excluded`, as a new
/// relist at `at`.
fn pod_relist(excluded: &str, at: UnixMillis) -> Vec<Delta> {
    let mut deltas = vec![Delta {
        seq: 1,
        at_ms: at,
        kind: Kind::Pod,
        namespace: None,
        op: DeltaOp::InitStarted,
        object: None,
        error: None,
    }];
    let listed = recorded_s1()
        .into_iter()
        .filter(|delta| delta.kind == Kind::Pod && delta.op == DeltaOp::InitApplied)
        .filter(|delta| !delta.object_json().unwrap_or_default().contains(excluded));
    for (index, mut delta) in listed.enumerate() {
        delta.seq = 2 + u64::try_from(index).expect("small list");
        delta.at_ms = at;
        deltas.push(delta);
    }
    deltas.push(Delta {
        seq: u64::try_from(deltas.len()).expect("small list") + 1,
        op: DeltaOp::InitDone,
        ..deltas[0].clone()
    });
    deltas
}

#[test]
fn first_display_reads_the_snapshot_as_cache() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let taken_at = record_session(&path);

    let restart = session_end() + 3_600_000;
    let (mut engine, handles) = disk_engine(&path, restart);
    engine.load_snapshot(restart).expect("snapshot loads");

    let view = handles.pods.load();
    assert_eq!(view.row_count(), INITIAL_POD_COUNT);
    assert_eq!(view.sections.len(), 1);
    assert_eq!(
        view.sections[0].freshness,
        Freshness::Cache { at: taken_at }
    );
    let state = engine.state();
    for (kind, namespace) in [
        (Kind::Pod, Some("web")),
        (Kind::ExternalSecret, Some("payments")),
        (Kind::Secret, Some("payments")),
        (Kind::Event, None),
    ] {
        assert_eq!(
            state.freshness_for(kind, namespace),
            Freshness::Cache { at: taken_at },
            "{kind:?} {namespace:?}"
        );
    }
    let eso = handles.external_secrets.load();
    assert_eq!(eso.row_count(), 4);

    // The chain runs on the cache: probable, labelled with the snapshot time.
    let start = ObjectKey::namespaced(Kind::Pod, "payments", S1_PODS[0]);
    let message = CommandMessage {
        generation: engine.generation(),
        body: Command::RequestChain { start },
    };
    engine.handle_command(&message);
    engine.tick(restart + 10);
    let chain = handles
        .events
        .try_iter()
        .find_map(|message| match message.body {
            Event::ChainUpdated { chain } => Some(chain),
            _ => None,
        })
        .expect("a chain");
    assert_eq!(chain.tracks[0].rule, kd_api::Code::RuleKeyMissingSyncFailed);
    assert_eq!(
        chain.tracks[0].certainty,
        kd_api::chain::Certainty::Probable
    );
    assert!(!chain.label.all_live);
    assert_eq!(chain.label.based_on, Some(taken_at));
}

#[test]
fn a_relist_replaces_the_cache_in_one_step_and_goes_live() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let taken_at = record_session(&path);

    let restart = session_end() + 3_600_000;
    let (mut engine, handles) = disk_engine(&path, restart);
    engine.load_snapshot(restart).expect("snapshot loads");

    let relist = pod_relist("frontend-5c8d-000", restart + 1_000);
    let (done, listing) = relist.split_last().expect("a relist");
    for delta in listing {
        let outcome = engine.apply_delta(delta, delta.at_ms);
        assert_eq!(outcome, ApplyOutcome::Buffered);
    }
    engine.publish(restart + 1_000);
    // While the list is in progress, the cache stays shown as it was.
    assert_eq!(
        engine.list_progress(&pods_scope()),
        Some(INITIAL_POD_COUNT - 1)
    );
    let during = handles.pods.load();
    assert_eq!(during.row_count(), INITIAL_POD_COUNT);
    assert_eq!(
        during.sections[0].freshness,
        Freshness::Cache { at: taken_at }
    );
    let new_pod = ObjectKey::namespaced(Kind::Pod, "web", "frontend-new-0");
    assert!(during.position_of(&new_pod).is_some());

    assert_eq!(
        engine.apply_delta(done, done.at_ms),
        ApplyOutcome::FreshnessChanged
    );
    engine.publish(restart + 1_001);
    let after = handles.pods.load();
    assert_eq!(after.row_count(), INITIAL_POD_COUNT - 1);
    assert_eq!(after.sections[0].freshness, Freshness::Live);
    assert_eq!(engine.list_progress(&pods_scope()), None);
    // Objects missing from the list are gone; listed ones are back as listed.
    assert!(after.position_of(&new_pod).is_none());
    let excluded = ObjectKey::namespaced(Kind::Pod, "web", "frontend-5c8d-000");
    assert!(after.position_of(&excluded).is_none());
    let job = ObjectKey::namespaced(Kind::Pod, "batch", "report-059");
    assert!(after.position_of(&job).is_some());

    // Other kinds stay cached until their own list completes.
    let state = engine.state();
    assert_eq!(state.freshness_for(Kind::Pod, Some("web")), Freshness::Live);
    assert_eq!(
        state.freshness_for(Kind::Secret, Some("payments")),
        Freshness::Cache { at: taken_at }
    );
}

#[test]
fn a_cluster_wide_list_replaces_narrower_cached_scopes() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let taken_at = record_session(&path);

    let restart = session_end() + 3_600_000;
    let (mut engine, _handles) = disk_engine(&path, restart);
    engine.load_snapshot(restart).expect("snapshot loads");
    assert_eq!(
        engine.state().freshness_for(Kind::Secret, Some("payments")),
        Freshness::Cache { at: taken_at }
    );

    // Secrets are now watched cluster-wide; only the payments Secret is listed.
    let db_credentials = recorded_s1()
        .into_iter()
        .find(|delta| {
            delta.kind == Kind::Secret
                && delta.op == DeltaOp::InitApplied
                && delta.namespace.as_deref() == Some("payments")
        })
        .expect("the payments Secret");
    let at = restart + 2_000;
    let start = Delta {
        seq: 1,
        at_ms: at,
        kind: Kind::Secret,
        namespace: None,
        op: DeltaOp::InitStarted,
        object: None,
        error: None,
    };
    let item = Delta {
        seq: 2,
        namespace: None,
        at_ms: at,
        ..db_credentials
    };
    let done = Delta {
        seq: 3,
        op: DeltaOp::InitDone,
        ..start.clone()
    };
    engine.replay(&[start, item, done]);

    let state = engine.state();
    assert_eq!(
        state.freshness_for(Kind::Secret, Some("payments")),
        Freshness::Live
    );
    assert_eq!(
        state.freshness_for(Kind::Secret, Some("web")),
        Freshness::Live
    );
    let secret_scopes: Vec<&Scope> = state
        .freshness
        .keys()
        .filter(|scope| scope.kind == Kind::Secret)
        .collect();
    assert_eq!(
        secret_scopes,
        vec![&Scope {
            kind: Kind::Secret,
            namespace: None
        }]
    );
    assert_eq!(state.secrets.len(), 1);
    drop(engine);

    // The store follows: after another restart, Secrets are cached cluster-wide only.
    let (mut reopened, _handles) = disk_engine(&path, restart + 10_000);
    reopened
        .load_snapshot(restart + 10_000)
        .expect("snapshot loads");
    let secret_scopes: Vec<Scope> = reopened
        .state()
        .freshness
        .keys()
        .filter(|scope| scope.kind == Kind::Secret)
        .cloned()
        .collect();
    assert_eq!(
        secret_scopes,
        vec![Scope {
            kind: Kind::Secret,
            namespace: None
        }]
    );
}

#[test]
fn a_store_a_save_finds_damaged_is_rebuilt_and_the_saves_go_on() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let (mut engine, handles) = disk_engine(&path, session_start());
    engine.replay(&recorded_s1());
    handles.events.try_iter().for_each(drop);
    let pods = engine.state().pods.len();

    // Every page but the first one is damaged while the file is open.
    let connection = engine.store().expect("a store").connection();
    connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .expect("checkpoint");
    connection
        .execute_batch("PRAGMA shrink_memory")
        .expect("no page in memory");
    let mut bytes = std::fs::read(&path).expect("the file");
    bytes[4_096..].fill(0xff);
    std::fs::write(&path, bytes).expect("write");

    let now = session_end() + 1_000;
    let mut deltas = pod_relist("nothing is left out", now).into_iter();
    let mut changed = deltas.nth(1).expect("a Pod");
    changed.op = DeltaOp::Applied;
    engine.apply_delta(&changed, now);
    engine.tick(now);
    let notices: Vec<(kd_api::Code, bool)> = handles
        .events
        .try_iter()
        .filter_map(|message| match message.body {
            Event::Notice { code, params } => {
                let copy = params.get(kd_api::codes::param::PATH);
                Some((code, copy.is_some_and(|copy| Path::new(copy).exists())))
            }
            _ => None,
        })
        .collect();
    assert_eq!(notices, [(kd_api::Code::StoreCorruptRebuilt, true)]);
    assert!(engine.store().is_some_and(|store| !store.is_in_memory()));

    // The new file holds the state, and what changes after.
    let removed = Delta {
        op: DeltaOp::Deleted,
        ..changed
    };
    engine.apply_delta(&removed, now + 1_000);
    engine.publish(now + 1_000);
    drop(engine);
    let store = SnapshotStore::open(&path).expect("store file");
    let saved = store.load_state().expect("snapshot").state;
    assert_eq!(saved.pods.len(), pods - 1);
}

#[test]
fn a_corrupt_store_is_rebuilt_with_a_notice() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    std::fs::write(&path, b"this is not a SQLite file at all, kd").expect("write");
    let (mut engine, handles) = disk_engine(&path, session_start());
    engine
        .load_snapshot(session_start())
        .expect("snapshot loads");
    let notices: Vec<kd_api::Code> = handles
        .events
        .try_iter()
        .filter_map(|message| match message.body {
            Event::Notice { code, .. } => Some(code),
            _ => None,
        })
        .collect();
    assert_eq!(notices, vec![kd_api::Code::StoreCorruptRebuilt]);
    let store = engine.store().expect("a store");
    assert!(!store.is_in_memory());
    engine.replay(&recorded_s1());
    assert_eq!(handles.pods.load().row_count(), INITIAL_POD_COUNT);
}
