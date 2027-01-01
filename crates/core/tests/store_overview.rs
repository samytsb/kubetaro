//! The overview history in the store: a version 1 file is migrated without losing its
//! snapshot, and the per-minute samples of the engine survive a restart (user decision
//! "compteurs dans le cache local"). The counters count nothing twice across relists,
//! nothing of a gap (a refusal that ends with a list is one), and a clock that jumps and comes back loses no row. A namespace
//! watch that stops keeps its objects only when a cluster-wide watch covers them again.

mod common;
mod engine_support;

use kd_api::overview::{NodeCounts, OverviewRange, Reading};
use kd_api::{Code, Command, CommandMessage, Event, Freshness, Kind, Scope, UnixMillis};
use kd_core::engine::{Engine, EngineConfig, UiHandles};
use kd_core::model::{Delta, DeltaOp, Pod, Sym};
use kd_core::overview::{
    Probe, ProbeOutcome, ProbeResult, ProbeValue, build_summary, secrets_overview,
};
use kd_core::store::{OverviewHistory, SCHEMA_VERSION, Sample, SnapshotChange, SnapshotStore};
use serde_json::{Value, json};

use engine_support::{memory_engine, session_start, time_at, uid};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

fn user_version(store: &SnapshotStore) -> u32 {
    store
        .connection()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("user_version")
}

#[test]
fn a_version_1_file_is_migrated_and_keeps_its_snapshot() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let at = session_start();
    {
        let mut store = SnapshotStore::open(&path).expect("store");
        let mut pod = Pod::default();
        pod.meta.name = Sym::new("api-0");
        pod.meta.namespace = Some(Sym::new("payments"));
        store
            .apply(&[SnapshotChange::Upsert(pod.into())], at)
            .expect("snapshot written");
        // What a version 1 build left: the same tables without the overview ones and
        // without the index of version 3.
        store
            .connection()
            .execute_batch(
                "DROP TABLE overview_sample; DROP TABLE overview_state;
                 DROP INDEX journal_external_secrets; PRAGMA user_version = 1;",
            )
            .expect("downgraded to version 1");
    }
    let mut store = SnapshotStore::open(&path).expect("a version 1 file opens");
    assert_eq!(user_version(&store), SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 3);
    let index: i64 = store
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index'
             AND name = 'journal_external_secrets'",
            [],
            |row| row.get(0),
        )
        .expect("index lookup");
    assert_eq!(index, 1, "the index of version 3 is added");
    assert_eq!(
        store.object_count().expect("count"),
        1,
        "the snapshot is kept"
    );
    assert!(store.read_overview().expect("overview").history.is_empty());

    let mut history = OverviewHistory::new();
    let sample = Sample {
        restarts: 7,
        ..Sample::default()
    };
    let change = history.record_minute(at, sample, at + MINUTE);
    store
        .write_overview(Some(&change), None)
        .expect("overview written");
    drop(store);
    let store = SnapshotStore::open(&path).expect("reopened");
    assert_eq!(store.read_overview().expect("overview").history, history);
    assert_eq!(store.load_state().expect("state").state.pods.len(), 1);
}

fn delta(seq: u64, at: UnixMillis, op: DeltaOp, object: Option<Value>) -> Delta {
    Delta {
        seq,
        at_ms: at,
        kind: Kind::Pod,
        namespace: None,
        op,
        object: object.map(|value| serde_json::value::to_raw_value(&value).expect("JSON")),
        error: None,
    }
}

/// A running Pod whose container restarted `restarts` times.
fn pod(name: &str, number: u64, restarts: u32) -> Value {
    json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {"name": name, "namespace": "payments", "uid": uid(number),
            "creationTimestamp": time_at(-3_600)},
        "spec": {"nodeName": "kwok-node-0", "containers": [{"name": "app", "image": "app:1"}]},
        "status": {"phase": "Running", "containerStatuses": [{"name": "app", "ready": true,
            "restartCount": restarts, "state": {"running": {"startedAt": time_at(-60)}}}]},
    })
}

fn engine_on(path: &std::path::Path, now: UnixMillis) -> (Engine, UiHandles) {
    let config = EngineConfig {
        store_path: Some(path.to_path_buf()),
        event_capacity: kd_core::engine::DEFAULT_EVENT_CAPACITY,
    };
    let (mut engine, handles) = Engine::new(config, now).expect("engine");
    engine.load_snapshot(now).expect("snapshot");
    (engine, handles)
}

fn subscribe(engine: &mut Engine, range: OverviewRange) {
    let message = CommandMessage {
        generation: engine.generation(),
        body: Command::SubscribeOverview { range },
    };
    engine.handle_command(&message);
}

/// The last series event of the channel.
fn last_series(handles: &UiHandles) -> Option<kd_api::OverviewSeries> {
    handles
        .events
        .try_iter()
        .filter_map(|message| match message.body {
            Event::OverviewSeriesUpdated { series } => Some(*series),
            _ => None,
        })
        .last()
}

#[test]
fn restarts_are_sampled_per_minute_and_survive_a_restart() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    // A whole minute, so that buckets are easy to name.
    let start = session_start();
    let (mut engine, handles) = engine_on(&path, start);
    let list = [
        delta(1, start, DeltaOp::InitStarted, None),
        delta(2, start, DeltaOp::InitApplied, Some(pod("api-0", 1, 4))),
        delta(3, start, DeltaOp::InitApplied, Some(pod("api-1", 2, 0))),
        delta(4, start, DeltaOp::InitDone, None),
    ];
    for item in &list {
        engine.apply_delta(item, start);
    }
    subscribe(&mut engine, OverviewRange::Hour);
    engine.tick(start + 1_000);
    let first = last_series(&handles).expect("a series at once");
    assert_eq!(first.buckets.len(), 60);
    // The first observation sets the baseline: the 4 restarts of api-0 are not counted.
    assert_eq!(first.buckets.last().map(|bucket| bucket.restarts), Some(0));

    // api-0 restarts three times during the first minute, api-1 once in the second.
    engine.apply_delta(
        &delta(
            5,
            start + 30_000,
            DeltaOp::Applied,
            Some(pod("api-0", 1, 7)),
        ),
        start + 30_000,
    );
    engine.tick(start + MINUTE + 1_000);
    engine.apply_delta(
        &delta(
            6,
            start + 70_000,
            DeltaOp::Applied,
            Some(pod("api-1", 2, 1)),
        ),
        start + 70_000,
    );
    engine.tick(start + 2 * MINUTE + 1_000);
    let series = last_series(&handles).expect("a series per closed minute");
    let restarts: Vec<u32> = series.buckets[57..]
        .iter()
        .map(|bucket| bucket.restarts)
        .collect();
    assert_eq!(restarts, vec![3, 1, 0]);
    assert_eq!(
        engine.overview_sampler().pods().counts().running,
        2,
        "Pods by status"
    );
    engine.publish(start + 2 * MINUTE + 2_000);
    drop(engine);

    // The app reopens five minutes later: the history is still there, with a gap.
    let reopened_at = start + 7 * MINUTE + 5_000;
    let (mut engine, handles) = engine_on(&path, reopened_at);
    subscribe(&mut engine, OverviewRange::Hour);
    engine.tick(reopened_at);
    let series = last_series(&handles).expect("a series");
    let by_start = |at: UnixMillis| {
        series
            .buckets
            .iter()
            .find(|bucket| bucket.start == at)
            .copied()
            .expect("bucket")
    };
    assert_eq!(by_start(start).restarts, 3);
    assert_eq!(by_start(start + MINUTE).restarts, 1);
    assert_eq!(by_start(start).covered, MINUTE);
    assert_eq!(
        by_start(start + 4 * MINUTE).covered,
        0,
        "the app was closed"
    );
    assert_eq!(series.collecting_since, Some(start));
    let day = {
        subscribe(&mut engine, OverviewRange::Day);
        engine.tick(reopened_at + 1_000);
        last_series(&handles).expect("a day series")
    };
    assert_eq!(day.buckets.len(), 24);
    assert_eq!(day.buckets.last().map(|bucket| bucket.restarts), Some(4));
}

#[test]
fn a_reading_whose_save_failed_is_saved_with_the_next_minute() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, _handles) = engine_on(&path, start);
    list_pods(&mut engine, start, 0);
    engine.apply_overview_reading(&ProbeOutcome {
        probe: Probe::Nodes,
        at: start,
        result: ProbeResult::Ready {
            value: ProbeValue::Nodes {
                counts: NodeCounts {
                    ready: 9,
                    ..NodeCounts::default()
                },
                rows: Vec::new(),
            },
            truncated: false,
        },
    });
    let run = |engine: &Engine, sql: &str| {
        let store = engine.store().expect("a store");
        store.connection().execute_batch(sql).expect("SQL");
    };
    run(
        &engine,
        "CREATE TEMP TRIGGER refuse BEFORE INSERT ON overview_state
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    );
    tick_live(&mut engine, start + MINUTE + 1_000);
    run(&engine, "DROP TRIGGER refuse");
    tick_live(&mut engine, start + 2 * MINUTE + 1_000);
    let store = engine.store().expect("a store");
    let readings = store.read_overview().expect("overview").readings;
    let nodes = readings.map(|readings| readings.nodes);
    assert!(
        matches!(&nodes, Some(Reading::Ready { value, .. }) if value.ready == 9),
        "{nodes:?}"
    );
}

/// A delta of the Event watches (both deliver into the cluster-wide Event scope).
fn event_delta(seq: u64, at: UnixMillis, op: DeltaOp, object: Option<Value>) -> Delta {
    Delta {
        kind: Kind::Event,
        ..delta(seq, at, op, object)
    }
}

/// A Warning Event about the `kind` named `api-0`, `count` times, first and last
/// `seconds` after the session start.
fn warning(name: &str, number: u64, kind: &str, count: u32, seconds: i64) -> Value {
    json!({
        "apiVersion": "v1", "kind": "Event",
        "metadata": {"name": name, "namespace": "payments", "uid": uid(number),
            "creationTimestamp": time_at(seconds)},
        "involvedObject": {"kind": kind, "namespace": "payments", "name": "api-0"},
        "type": "Warning", "reason": "BackOff", "message": "Back-off restarting",
        "count": count, "firstTimestamp": time_at(seconds), "lastTimestamp": time_at(seconds),
    })
}

/// The Pod list of the session: api-0 with `restarts`, at `at`.
fn list_pods(engine: &mut Engine, at: UnixMillis, restarts: u32) {
    for item in [
        delta(1, at, DeltaOp::InitStarted, None),
        delta(2, at, DeltaOp::InitApplied, Some(pod("api-0", 1, restarts))),
        delta(3, at, DeltaOp::InitDone, None),
    ] {
        engine.apply_delta(&item, at);
    }
}

/// A proof of life of the Pod watch (a bookmark), then a tick, at `at`.
fn tick_live(engine: &mut Engine, at: UnixMillis) {
    engine.apply_delta(&delta(4, at, DeltaOp::Heartbeat, None), at);
    engine.tick(at);
}

/// The starts of the recorded minutes.
fn recorded(engine: &Engine) -> Vec<UnixMillis> {
    let history = engine.overview_sampler().history();
    history.minutes.keys().copied().collect()
}

#[test]
fn a_relist_of_the_eso_events_then_of_the_warnings_counts_nothing_again() {
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    let failing = warning("db.1", 10, "ExternalSecret", 1, -600);
    let backoff = warning("api-0.1", 11, "Pod", 5, 5);
    let eso_list = |at: UnixMillis| {
        [
            event_delta(1, at, DeltaOp::InitStarted, None),
            event_delta(2, at, DeltaOp::InitApplied, Some(failing.clone())),
            event_delta(3, at, DeltaOp::InitDone, None),
        ]
    };
    // The ESO Event watch lists, then the Warning watch adds a Pod Event created after
    // the start: its five occurrences count.
    for item in eso_list(start + 1_000) {
        engine.apply_delta(&item, item.at_ms);
    }
    let added = event_delta(4, start + 6_000, DeltaOp::Applied, Some(backoff.clone()));
    engine.apply_delta(&added, added.at_ms);
    engine.tick(start + MINUTE + 1_000);
    // A wake-up or a 410: the ESO watch lists again (without the Pod Event, which it
    // removes from the state), then the Warning watch lists again.
    for item in eso_list(start + MINUTE + 10_000) {
        engine.apply_delta(&item, item.at_ms);
    }
    let again = event_delta(5, start + MINUTE + 12_000, DeltaOp::Applied, Some(backoff));
    engine.apply_delta(&again, again.at_ms);
    engine.tick(start + 2 * MINUTE + 1_000);
    let minutes = &engine.overview_sampler().history().minutes;
    assert_eq!(minutes[&start].warnings, 5);
    assert_eq!(
        minutes[&(start + MINUTE)].warnings,
        0,
        "the relists count no occurrence again"
    );
    assert_eq!(engine.state().events.len(), 2);
}

#[test]
fn the_restarts_of_a_day_ago_cover_the_same_sixty_minutes_as_the_last_hour() {
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    list_pods(&mut engine, start, 0);
    // One restart per minute for 26 hours, ticks off the minute boundary like the
    // wall clock of the host.
    let mut now = start;
    for minute in 1..=26 * 60 {
        now = start + minute * MINUTE + 30_000;
        engine.tick(now);
        let restarts = u32::try_from(minute).expect("small");
        let restarted = delta(
            10 + u64::from(restarts),
            now,
            DeltaOp::Applied,
            Some(pod("api-0", 1, restarts)),
        );
        engine.apply_delta(&restarted, now);
    }
    let summary = build_summary(engine.state(), engine.overview_sampler(), now + 10_000);
    assert_eq!(summary.pods.restarts_last_hour, 60);
    assert_eq!(
        summary.pods.restarts_day_ago,
        Some(60),
        "the same rate a day ago reads the same"
    );
}

/// A refusal of the watch of `kind` (cluster-wide), at `at`.
fn refusal(kind: Kind, seq: u64, at: UnixMillis) -> Delta {
    Delta {
        kind,
        error: Some(Code::RbacForbidden),
        ..delta(seq, at, DeltaOp::WatchError, None)
    }
}

#[test]
fn restarts_of_a_refusal_are_not_counted_when_the_pods_list_again() {
    // The API server restarted and refused the Pod watch for a moment (its RBAC caches
    // were not synced): the static Pods restarted meanwhile, and the list that ends the
    // refusal does not count those restarts.
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    list_pods(&mut engine, start, 0);
    engine.tick(start + 1_000);
    let refused = refusal(Kind::Pod, 4, start + 10_000);
    engine.apply_delta(&refused, refused.at_ms);
    list_pods(&mut engine, start + 20_000, 3);
    engine.tick(start + MINUTE + 1_000);
    assert_eq!(recorded(&engine), vec![start]);
    assert_eq!(
        engine.overview_sampler().history().minutes[&start].restarts,
        0,
        "the restarts of the refusal are not counted"
    );
}

#[test]
fn warning_occurrences_of_a_refusal_are_not_counted_when_the_events_list_again() {
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    let listed = |count: u32, at: UnixMillis| {
        let event = warning("db.1", 10, "ExternalSecret", count, -600);
        [
            event_delta(1, at, DeltaOp::InitStarted, None),
            event_delta(2, at, DeltaOp::InitApplied, Some(event)),
            event_delta(3, at, DeltaOp::InitDone, None),
        ]
    };
    for item in listed(1, start + 1_000) {
        engine.apply_delta(&item, item.at_ms);
    }
    engine.tick(start + 2_000);
    let refused = refusal(Kind::Event, 4, start + 10_000);
    engine.apply_delta(&refused, refused.at_ms);
    // Six more occurrences during the refusal.
    for item in listed(7, start + 20_000) {
        engine.apply_delta(&item, item.at_ms);
    }
    engine.tick(start + MINUTE + 1_000);
    assert_eq!(
        engine.overview_sampler().history().minutes[&start].warnings,
        0,
        "the occurrences of the refusal are not counted"
    );
}

#[test]
fn syncs_of_a_lost_watch_are_not_counted_in_the_minute_it_comes_back() {
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    let listed = |refreshed: i64, at: UnixMillis| {
        let object = database_secret(refreshed, "True", -7_200);
        [
            es_delta(1, at, DeltaOp::InitStarted, None),
            es_delta(2, at, DeltaOp::InitApplied, Some(object)),
            es_delta(3, at, DeltaOp::InitDone, None),
        ]
    };
    list_pods(&mut engine, start, 0);
    for item in listed(-600, start) {
        engine.apply_delta(&item, start);
    }
    // The ExternalSecrets are lost for four minutes, the Pods are not.
    let lost = es_delta(4, start + 10_000, DeltaOp::WatchError, None);
    engine.apply_delta(&lost, lost.at_ms);
    for minute in 1..=4 {
        tick_live(&mut engine, start + minute * MINUTE + 1_000);
    }
    // It synced meanwhile, at 02:30.
    for item in listed(150, start + 4 * MINUTE + 10_000) {
        engine.apply_delta(&item, item.at_ms);
    }
    tick_live(&mut engine, start + 5 * MINUTE + 1_000);
    // It syncs again while the watch is there.
    let synced = database_secret(310, "True", -7_200);
    let synced = es_delta(5, start + 311_000, DeltaOp::Applied, Some(synced));
    engine.apply_delta(&synced, synced.at_ms);
    tick_live(&mut engine, start + 6 * MINUTE + 1_000);
    let minutes = &engine.overview_sampler().history().minutes;
    let counted = |minute: i64| minutes[&(start + minute * MINUTE)].syncs_succeeded;
    assert_eq!((counted(4), counted(5)), (0, 1));
}

#[test]
fn restarts_of_a_sleep_never_land_in_the_minute_of_the_wake_up() {
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    list_pods(&mut engine, start, 4);
    engine.tick(start + 1_000);
    engine.tick(start + MINUTE + 1_000);
    // Eight hours of sleep: the engine ticks once before the host notices the
    // wake-up, then the Pod watch resumes.
    let wake = start + 8 * HOUR + 2_000;
    engine.tick(wake);
    engine.note_wake(wake + 3_000);
    let resumed = delta(5, wake + 4_000, DeltaOp::Heartbeat, None);
    engine.apply_delta(&resumed, resumed.at_ms);
    engine.tick(wake + 5_000);
    // The watch catches up in the next minute: 40 restarts happened during the sleep,
    // then one more.
    let next = start + 8 * HOUR + MINUTE;
    engine.tick(next + 1_000);
    for (seq, at, restarts) in [(6, next + 10_000, 44), (7, next + 20_000, 45)] {
        let item = delta(seq, at, DeltaOp::Applied, Some(pod("api-0", 1, restarts)));
        engine.apply_delta(&item, at);
    }
    engine.tick(next + MINUTE + 1_000);
    // The minute open during the sleep (its Pod watch went silent) and the minute of
    // the wake-up are not recorded.
    assert_eq!(recorded(&engine), vec![start, next]);
    assert_eq!(
        engine.overview_sampler().history().minutes[&next].restarts,
        1
    );
}

#[test]
fn minutes_without_a_live_pod_watch_are_not_covered() {
    let start = session_start();
    let (mut engine, handles) = memory_engine(1_024);
    list_pods(&mut engine, start, 4);
    subscribe(&mut engine, OverviewRange::Hour);
    engine.tick(start + 1_000);
    engine.tick(start + MINUTE + 1_000);
    // The VPN drops: the Pod watch fails and retries for three minutes.
    let failed = delta(5, start + MINUTE + 10_000, DeltaOp::WatchError, None);
    engine.apply_delta(&failed, failed.at_ms);
    for minute in 2..=4 {
        engine.tick(start + minute * MINUTE + 1_000);
    }
    // It resumes, then catches up six restarts in the next minute.
    let resumed = delta(6, start + 4 * MINUTE + 10_000, DeltaOp::Heartbeat, None);
    engine.apply_delta(&resumed, resumed.at_ms);
    engine.tick(start + 5 * MINUTE + 1_000);
    let caught_up = delta(
        7,
        start + 5 * MINUTE + 10_000,
        DeltaOp::Applied,
        Some(pod("api-0", 1, 10)),
    );
    engine.apply_delta(&caught_up, caught_up.at_ms);
    engine.tick(start + 6 * MINUTE + 1_000);
    assert_eq!(recorded(&engine), vec![start, start + 5 * MINUTE]);
    assert_eq!(
        engine.overview_sampler().history().minutes[&(start + 5 * MINUTE)].restarts,
        0
    );
    let series = last_series(&handles).expect("a series per closed minute");
    let covered = |at: UnixMillis| {
        series
            .buckets
            .iter()
            .find(|bucket| bucket.start == at)
            .map(|bucket| bucket.covered)
            .expect("bucket")
    };
    assert_eq!(covered(start), MINUTE);
    for minute in 1..=4 {
        assert_eq!(
            covered(start + minute * MINUTE),
            0,
            "minute {minute} is hatched"
        );
    }
    assert_eq!(covered(start + 5 * MINUTE), MINUTE);
}

/// The app is opened as a minute begins: it holds no count until something is read, then the
/// whole of it does.
#[test]
fn a_minute_counts_nothing_before_the_first_list() {
    let start = session_start();
    let (mut engine, handles) = memory_engine(1_024);
    subscribe(&mut engine, OverviewRange::Hour);
    engine.tick(start + 100);
    let series = last_series(&handles).expect("the first series");
    let covered = series.buckets.iter().map(|bucket| bucket.covered);
    assert_eq!(covered.sum::<i64>(), 0, "nothing was read yet");
    list_pods(&mut engine, start + 5_000, 1);
    for second in 5..=60 {
        engine.tick(start + second * 1_000);
    }
    let minutes = &engine.overview_sampler().history().minutes;
    assert!(minutes.contains_key(&start), "{minutes:?}");
}

/// The network goes and stays away: the minute it went in loses its count once it is too long to
/// be kept, and a minute that opens later never has one. The page is told at once, not at the next
/// minute.
#[test]
fn a_minute_without_its_sources_has_no_count_on_the_page() {
    let start = session_start();
    let (mut engine, handles) = memory_engine(1_024);
    subscribe(&mut engine, OverviewRange::Hour);
    list_pods(&mut engine, start + 100, 1);
    let mut seen = Vec::new();
    for second in 1..=200 {
        let at = start + second * 1_000;
        match second {
            ..80 => tick_live(&mut engine, at),
            80 => {
                engine.apply_delta(&delta(5, at, DeltaOp::WatchError, None), at);
                engine.tick(at);
            }
            _ => engine.tick(at),
        }
        if let Some(series) = last_series(&handles) {
            let open = series.buckets.last().expect("a minute is open");
            seen.push((second, open.start - start, open.covered));
        }
    }
    let expected = [
        (1, 0, MINUTE),
        (60, MINUTE, MINUTE),
        // 15 s after the last tick that found the sources live.
        (94, MINUTE, 0),
        (120, 2 * MINUTE, 0),
        (180, 3 * MINUTE, 0),
    ];
    assert_eq!(seen, expected, "second, minute, time counted");
    assert_eq!(recorded(&engine), [start]);
}

/// A minute that opens while a list is read again has its count as soon as the list is there.
#[test]
fn a_minute_that_opens_during_a_short_hole_is_counted_once_it_is_over() {
    let start = session_start();
    let (mut engine, handles) = memory_engine(1_024);
    subscribe(&mut engine, OverviewRange::Hour);
    list_pods(&mut engine, start + 100, 1);
    for second in 1..59 {
        tick_live(&mut engine, start + second * 1_000);
    }
    let lost = start + 59_000;
    engine.apply_delta(&delta(5, lost, DeltaOp::WatchError, None), lost);
    engine.tick(lost);
    let covered = |handles: &UiHandles| {
        let series = last_series(handles).expect("the page is told");
        series.buckets.last().expect("a minute is open").covered
    };
    engine.tick(start + MINUTE);
    assert_eq!(covered(&handles), 0, "nobody counts yet");
    list_pods(&mut engine, start + MINUTE + 2_000, 1);
    engine.tick(start + MINUTE + 2_000);
    assert_eq!(covered(&handles), MINUTE);
    for second in 3..=60 {
        tick_live(&mut engine, start + MINUTE + second * 1_000);
    }
    assert_eq!(recorded(&engine), [start, start + MINUTE]);
}

/// The server ends a watch in the normal course of things (410): its list is read again at once.
#[test]
fn a_watch_that_is_read_again_at_once_leaves_no_hole_and_loses_no_count() {
    let start = session_start();
    let (mut engine, _handles) = memory_engine(1_024);
    let events = |count: u32, at: UnixMillis| {
        let event = warning("db.1", 10, "Pod", count, 5);
        [
            event_delta(1, at, DeltaOp::InitStarted, None),
            event_delta(2, at, DeltaOp::InitApplied, Some(event)),
            event_delta(3, at, DeltaOp::InitDone, None),
        ]
    };
    let secrets = |refreshed: i64, at: UnixMillis| {
        let object = database_secret(refreshed, "True", -7_200);
        [
            es_delta(1, at, DeltaOp::InitStarted, None),
            es_delta(2, at, DeltaOp::InitApplied, Some(object)),
            es_delta(3, at, DeltaOp::InitDone, None),
        ]
    };
    // The three lists at `seconds`, then the ticks of the host until `until`.
    let list = |engine: &mut Engine, seconds: i64, count: u32| {
        let at = start + seconds * 1_000;
        list_pods(engine, at, count);
        for item in events(count, at).iter().chain(&secrets(seconds - 1, at)) {
            engine.apply_delta(item, at);
        }
    };
    let run = |engine: &mut Engine, from: i64, until: i64| {
        for step in from * 10..until * 10 {
            engine.tick(start + step * 100);
        }
    };
    let lose = |engine: &mut Engine, seconds: i64| {
        let at = start + seconds * 1_000;
        let error = Some(Code::WatchRelist);
        for lost in [
            delta(9, at, DeltaOp::WatchError, None),
            event_delta(9, at, DeltaOp::WatchError, None),
            es_delta(9, at, DeltaOp::WatchError, None),
        ] {
            engine.apply_delta(&Delta { error, ..lost }, at);
        }
    };
    list(&mut engine, 0, 1);
    run(&mut engine, 0, 90);
    // Two seconds in the middle of a minute, then two around the end of one.
    for (lost, back, count, until) in [(90, 92, 3, 179), (179, 181, 4, 250)] {
        lose(&mut engine, lost);
        run(&mut engine, lost, back);
        list(&mut engine, back, count);
        run(&mut engine, back, until);
    }
    // Twenty seconds are a real part of a minute: what happened in them is not known.
    lose(&mut engine, 250);
    run(&mut engine, 250, 270);
    list(&mut engine, 270, 9);
    run(&mut engine, 270, 301);
    let minutes = &engine.overview_sampler().history().minutes;
    let counted = |minute: i64| {
        minutes.get(&(start + minute * MINUTE)).map(|sample| {
            let pods = sample.pods.map(|pods| pods.running);
            (
                sample.restarts,
                sample.warnings,
                sample.syncs_succeeded,
                pods,
            )
        })
    };
    assert_eq!(counted(0), Some((0, 1, 0, Some(1))), "a first list");
    assert_eq!(counted(1), Some((2, 2, 1, Some(1))), "counted once");
    assert_eq!(counted(2), Some((0, 0, 0, Some(1))), "lost at its end");
    assert_eq!(counted(3), Some((1, 1, 1, Some(1))), "when it is read");
    assert_eq!(counted(4), None, "a hole");
}

#[test]
fn a_clock_jump_and_back_within_the_grace_period_loses_no_row() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, _handles) = engine_on(&path, start);
    list_pods(&mut engine, start, 0);
    let mut now = start;
    for minute in 1..=30 {
        now = start + minute * MINUTE + 1_000;
        tick_live(&mut engine, now);
    }
    let stored = |engine: &Engine| {
        engine
            .store()
            .expect("store")
            .read_overview()
            .expect("overview")
            .history
    };
    let before = stored(&engine);
    assert_eq!(before.minutes.len(), 30);
    // The date is set eight days ahead: the engine ticks before the host notices it,
    // the Pod watch goes on, and three minutes pass.
    let ahead = now + 8 * DAY;
    engine.tick(ahead);
    engine.note_wake(ahead + 3_000);
    let proof = delta(5, ahead + 4_000, DeltaOp::Heartbeat, None);
    engine.apply_delta(&proof, proof.at_ms);
    for step in 1..=3 {
        tick_live(&mut engine, ahead + step * MINUTE);
    }
    assert!(
        recorded(&engine).iter().any(|minute| *minute > ahead),
        "minutes are recorded meanwhile"
    );
    // The date is set back, the grace period ends, and minutes go on.
    let back = start + 32 * MINUTE + 1_000;
    engine.tick(back);
    engine.note_wake(back + 3_000);
    let proof = delta(6, back + 4_000, DeltaOp::Heartbeat, None);
    engine.apply_delta(&proof, proof.at_ms);
    for minute in 33..=50 {
        now = start + minute * MINUTE + 1_000;
        tick_live(&mut engine, now);
    }
    let after = stored(&engine);
    for minute in before.minutes.keys() {
        assert!(
            after.minutes.contains_key(minute),
            "minute {minute} is kept"
        );
    }
    for hour in before.hours.keys() {
        assert!(after.hours.contains_key(hour), "hour {hour} is kept");
    }
    let latest = start + 50 * MINUTE;
    assert!(
        after.minutes.keys().all(|minute| *minute <= latest),
        "no future minute"
    );
    assert!(
        after.hours.keys().all(|hour| *hour <= latest),
        "no future hour"
    );
    assert_eq!(&after, engine.overview_sampler().history());
}

#[test]
fn a_clock_set_back_for_longer_than_the_grace_period_deletes_no_stored_row() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, _handles) = engine_on(&path, start);
    list_pods(&mut engine, start, 0);
    let mut now = start;
    for minute in 1..=40 {
        now = start + minute * MINUTE + 1_000;
        tick_live(&mut engine, now);
    }
    let stored = |engine: &Engine| {
        engine
            .store()
            .expect("store")
            .read_overview()
            .expect("overview")
            .history
    };
    let before = stored(&engine);
    assert_eq!(before.minutes.len(), 40);
    // The date is set back a day (a test, a VM restored with an old clock) for a
    // quarter of an hour.
    let back = now - DAY;
    engine.tick(back);
    engine.note_wake(back + 3_000);
    let proof = delta(5, back + 4_000, DeltaOp::Heartbeat, None);
    engine.apply_delta(&proof, proof.at_ms);
    for minute in 1..=15 {
        tick_live(&mut engine, back + minute * MINUTE);
    }
    let after = stored(&engine);
    for minute in before.minutes.keys() {
        assert!(
            after.minutes.contains_key(minute),
            "minute {minute} is kept"
        );
    }
    for hour in before.hours.keys() {
        assert!(after.hours.contains_key(hour), "hour {hour} is kept");
    }
    assert_eq!(&after, engine.overview_sampler().history());
}

/// A delta of the per-namespace watch of `kind` in `namespace`.
fn scoped(
    kind: Kind,
    namespace: &str,
    seq: u64,
    at: UnixMillis,
    op: DeltaOp,
    object: Option<Value>,
) -> Delta {
    Delta {
        kind,
        namespace: Some(namespace.to_string()),
        ..delta(seq, at, op, object)
    }
}

/// A running Pod of `namespace` whose container restarted `restarts` times.
fn pod_in(namespace: &str, name: &str, number: u64, restarts: u32) -> Value {
    let mut pod = pod(name, number, restarts);
    pod["metadata"]["namespace"] = json!(namespace);
    pod
}

/// The list of the per-namespace watch of `kind` in `namespace`, at `at`.
fn list_in(engine: &mut Engine, kind: Kind, namespace: &str, at: UnixMillis, objects: &[Value]) {
    engine.apply_delta(
        &scoped(kind, namespace, 1, at, DeltaOp::InitStarted, None),
        at,
    );
    for object in objects {
        let item = scoped(
            kind,
            namespace,
            2,
            at,
            DeltaOp::InitApplied,
            Some(object.clone()),
        );
        engine.apply_delta(&item, at);
    }
    engine.apply_delta(&scoped(kind, namespace, 3, at, DeltaOp::InitDone, None), at);
}

fn scope(kind: Kind, namespace: &str) -> Scope {
    Scope {
        kind,
        namespace: Some(namespace.to_string()),
    }
}

/// What is open in a namespace that the app stops following is not resolved: nobody can tell.
#[test]
fn the_problems_of_a_namespace_dropped_from_the_plan_are_not_resolved() {
    let failing = |namespace: &str, name: &str, number| {
        let mut pod = pod_in(namespace, name, number, 7);
        pod["status"]["containerStatuses"][0]["ready"] = json!(false);
        pod["status"]["containerStatuses"][0]["state"] =
            json!({"waiting": {"reason": "CrashLoopBackOff", "message": "back-off"}});
        pod
    };
    let start = session_start();
    let (mut engine, _handles) = memory_engine(1_024);
    for (namespace, pod) in [
        ("payments", failing("payments", "api-0", 1)),
        ("web", failing("web", "front-0", 2)),
    ] {
        list_in(&mut engine, Kind::Pod, namespace, start, &[pod]);
    }
    let mut now = start;
    let mut run = |engine: &mut Engine, seconds: i64| {
        for _ in 0..seconds / 5 {
            now += 5_000;
            engine.tick(now);
        }
        now
    };
    // Long enough for two recomputes: a problem seen once never resolves.
    let at = run(&mut engine, 180);
    assert!(engine.issues_revision() >= 2);
    assert_eq!(engine.issue_list().open.len(), 2);
    engine.unwatch(&scope(Kind::Pod, "web"), true, at);
    let at = run(&mut engine, 180);
    assert_eq!(engine.issue_list().open.len(), 1, "it is not shown either");
    assert_eq!(engine.issue_list().resolved, []);

    // The Pod of a namespace that is followed really goes: its problem is resolved.
    list_in(&mut engine, Kind::Pod, "payments", at, &[]);
    run(&mut engine, 180);
    let resolved: Vec<&str> = (engine.issue_list().resolved.iter())
        .map(|resolved| resolved.issue.cause.key.name.as_str())
        .collect();
    assert_eq!(resolved, ["api-0"]);
}

#[test]
fn a_namespace_dropped_from_the_plan_never_holds_back_the_minutes() {
    // Pods refused cluster-wide: one watch per namespace. `web` leaves the plan (the
    // selected Pod changed): the host stops its watch, which proves no life any more.
    let start = session_start();
    let (mut engine, _handles) = memory_engine(1_024);
    list_in(
        &mut engine,
        Kind::Pod,
        "payments",
        start,
        &[pod_in("payments", "api-0", 1, 0)],
    );
    list_in(
        &mut engine,
        Kind::Pod,
        "web",
        start,
        &[pod_in("web", "front-0", 2, 0)],
    );
    let proof =
        |seq, namespace: &str, at| scoped(Kind::Pod, namespace, seq, at, DeltaOp::Heartbeat, None);
    for minute in 1..=5 {
        let at = start + minute * MINUTE + 1_000;
        engine.apply_delta(&proof(10, "payments", at), at);
        engine.apply_delta(&proof(11, "web", at), at);
        engine.tick(at);
    }
    let dropped_at = start + 5 * MINUTE + 2_000;
    engine.unwatch(&scope(Kind::Pod, "web"), true, dropped_at);
    assert!(
        !engine
            .state()
            .freshness
            .contains_key(&scope(Kind::Pod, "web"))
    );
    assert!(
        engine
            .state()
            .pods
            .keys()
            .all(|key| key.namespace.as_deref() == Some("payments")),
        "nothing of the dropped namespace is shown as current"
    );
    let mut now = dropped_at;
    for minute in 6..=20 {
        now = start + minute * MINUTE + 1_000;
        engine.apply_delta(&proof(12, "payments", now), now);
        engine.tick(now);
    }
    let restarted = scoped(
        Kind::Pod,
        "payments",
        13,
        now + 1_000,
        DeltaOp::Applied,
        Some(pod_in("payments", "api-0", 1, 1)),
    );
    engine.apply_delta(&restarted, restarted.at_ms);
    engine.tick(now + MINUTE);
    let minutes = recorded(&engine);
    assert_eq!(minutes.len(), 21, "{minutes:?}");
    assert_eq!(
        engine.overview_sampler().history().minutes[&(start + 20 * MINUTE)].restarts,
        1
    );
}

#[test]
fn a_namespace_only_in_the_snapshot_never_holds_back_the_minutes() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, _handles) = engine_on(&path, start);
    list_in(
        &mut engine,
        Kind::Pod,
        "payments",
        start,
        &[pod_in("payments", "api-0", 1, 0)],
    );
    list_in(
        &mut engine,
        Kind::Pod,
        "web",
        start,
        &[pod_in("web", "front-0", 2, 0)],
    );
    engine.publish(start + 1_000);
    drop(engine);
    // The next session watches `payments` only (`web` has no ExternalSecret any more):
    // `web` stays read from the snapshot.
    let reopened = start + HOUR;
    let (mut engine, _handles) = engine_on(&path, reopened);
    assert!(matches!(
        engine.state().freshness.get(&scope(Kind::Pod, "web")),
        Some(Freshness::Cache { .. })
    ));
    list_in(
        &mut engine,
        Kind::Pod,
        "payments",
        reopened,
        &[pod_in("payments", "api-0", 1, 0)],
    );
    for minute in 1..=30 {
        let at = reopened + minute * MINUTE + 1_000;
        let proof = scoped(Kind::Pod, "payments", 10, at, DeltaOp::Heartbeat, None);
        engine.apply_delta(&proof, at);
        engine.tick(at);
    }
    let session: Vec<UnixMillis> = recorded(&engine)
        .into_iter()
        .filter(|minute| *minute >= reopened)
        .collect();
    assert_eq!(session.len(), 30, "{session:?}");
}

/// The metadata of a Secret of `namespace`.
fn secret_in(namespace: &str, name: &str, number: u64) -> Value {
    json!({
        "apiVersion": "meta.k8s.io/v1",
        "kind": "PartialObjectMetadata",
        "metadata": {"name": name, "namespace": namespace, "uid": uid(number)},
    })
}

#[test]
fn the_secrets_of_a_namespace_no_longer_watched_are_not_counted() {
    // The selected Pod moves from `payments` to `web`: the host stops the Secret watch
    // of `payments` and starts the one of `web`.
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    let payments = [
        secret_in("payments", "db", 1),
        secret_in("payments", "tls", 2),
    ];
    list_in(&mut engine, Kind::Secret, "payments", start, &payments);
    assert_eq!(secrets_overview(engine.state()).total, 2);
    list_in(
        &mut engine,
        Kind::Secret,
        "web",
        start + 1_000,
        &[secret_in("web", "front", 3)],
    );
    engine.unwatch(&scope(Kind::Secret, "payments"), false, start + 2_000);
    let secrets = secrets_overview(engine.state());
    assert_eq!(secrets.total, 1, "{secrets:?}");
    assert_eq!(secrets.freshness, Freshness::Live);
    assert!(
        engine
            .state()
            .secrets
            .keys()
            .all(|key| key.namespace.as_deref() == Some("web"))
    );
    // Three minutes later, nothing of `payments` is "possibly stale".
    engine.tick(start + 10 * MINUTE);
    assert!(
        !engine
            .state()
            .freshness
            .contains_key(&scope(Kind::Secret, "payments"))
    );
}

#[test]
fn the_external_secrets_of_a_dropped_namespace_stay_to_bring_it_back() {
    // A namespace pushed out of the fallback plan by the cap: its ExternalSecrets are
    // what puts it back in the namespaces of interest, so they stay.
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    let external_secret = json!({
        "apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
        "metadata": {"name": "db", "namespace": "web", "uid": uid(1)},
        "spec": {"secretStoreRef": {"kind": "SecretStore", "name": "source"},
            "target": {"name": "db"}},
    });
    list_in(
        &mut engine,
        Kind::ExternalSecret,
        "web",
        start,
        &[external_secret],
    );
    engine.unwatch(&scope(Kind::ExternalSecret, "web"), true, start + 1_000);
    assert_eq!(engine.state().external_secrets.len(), 1);
    assert!(
        engine
            .state()
            .freshness
            .contains_key(&scope(Kind::ExternalSecret, "web"))
    );
}

#[test]
fn a_namespace_covered_again_by_the_cluster_wide_watch_keeps_its_objects() {
    // Pods refused cluster-wide for a moment (a restarting API server): watched in
    // `payments` and `web`. The cluster-wide watch lists again, then the host stops the
    // per-namespace watches: the Pods stay, the cluster-wide list holds them.
    let start = session_start();
    let (mut engine, _handles) = memory_engine(1_024);
    let cluster = |seq, op, object| delta(seq, start, op, object);
    let payments = pod_in("payments", "api-0", 1, 0);
    let web = pod_in("web", "front-0", 2, 0);
    engine.apply_delta(&cluster(1, DeltaOp::InitStarted, None), start);
    engine.apply_delta(&cluster(2, DeltaOp::InitApplied, Some(web.clone())), start);
    engine.apply_delta(&cluster(3, DeltaOp::InitDone, None), start);
    let refused = Delta {
        error: Some(kd_api::Code::RbacForbidden),
        ..cluster(4, DeltaOp::WatchError, None)
    };
    engine.apply_delta(&refused, start + 1_000);
    list_in(
        &mut engine,
        Kind::Pod,
        "web",
        start + 2_000,
        std::slice::from_ref(&web),
    );
    list_in(
        &mut engine,
        Kind::Pod,
        "payments",
        start + 2_000,
        std::slice::from_ref(&payments),
    );
    let cluster_wide = Scope {
        kind: Kind::Pod,
        namespace: None,
    };

    // Still refused cluster-wide: a namespace that leaves the plan is forgotten (the
    // refused scope covers nothing, even when the host does not say so).
    engine.unwatch(&scope(Kind::Pod, "payments"), false, start + 3_000);
    assert_eq!(engine.state().pods.len(), 1);

    let at = start + 4_000;
    let listed = |seq, op, object| delta(seq, at, op, object);
    engine.apply_delta(&listed(5, DeltaOp::InitStarted, None), at);
    engine.apply_delta(&listed(6, DeltaOp::InitApplied, Some(payments)), at);
    engine.apply_delta(&listed(7, DeltaOp::InitApplied, Some(web)), at);
    engine.apply_delta(&listed(8, DeltaOp::InitDone, None), at);
    engine.unwatch(&scope(Kind::Pod, "web"), false, at + 1_000);
    assert_eq!(
        engine.state().pods.len(),
        2,
        "the cluster-wide list holds them"
    );
    assert_eq!(
        engine.state().freshness.get(&cluster_wide),
        Some(&Freshness::Live)
    );
    assert!(
        !engine
            .state()
            .freshness
            .contains_key(&scope(Kind::Pod, "web"))
    );
    assert_eq!(
        engine.state().freshness_for(Kind::Pod, Some("web")),
        Freshness::Live
    );
    // Long after, the stopped namespace watch never turns "possibly stale".
    let later = at + 10 * MINUTE;
    engine.apply_delta(&delta(9, later, DeltaOp::Heartbeat, None), later);
    engine.tick(later);
    assert_eq!(
        engine.state().freshness_for(Kind::Pod, Some("web")),
        Freshness::Live
    );
}

#[test]
fn a_namespace_still_in_the_fallback_is_forgotten_after_a_cluster_wide_event_list() {
    // The Warning Event watch is refused, the ESO Event watch is not: the ESO list makes
    // the cluster-wide Event scope live, but nothing cluster-wide reads the Warning
    // Events. A namespace that leaves the fallback plan loses its Warning Events.
    let start = session_start();
    let (mut engine, _handles) = memory_engine(64);
    for item in [
        event_delta(1, start, DeltaOp::InitStarted, None),
        event_delta(2, start, DeltaOp::InitDone, None),
    ] {
        engine.apply_delta(&item, start);
    }
    let back_off = warning("api-0.1", 11, "Pod", 3, 0);
    list_in(
        &mut engine,
        Kind::Event,
        "payments",
        start + 1_000,
        &[back_off],
    );
    assert_eq!(engine.state().events.len(), 1);
    engine.unwatch(&scope(Kind::Event, "payments"), true, start + 2_000);
    assert!(
        engine.state().events.is_empty(),
        "nothing reads it any more"
    );
    assert!(
        !engine
            .state()
            .freshness
            .contains_key(&scope(Kind::Event, "payments"))
    );
}

/// A delta of the cluster-wide ExternalSecret watch.
fn es_delta(seq: u64, at: UnixMillis, op: DeltaOp, object: Option<Value>) -> Delta {
    Delta {
        kind: Kind::ExternalSecret,
        ..delta(seq, at, op, object)
    }
}

/// `payments/db`: its last sync at `refreshed` (seconds from the session start) and its
/// `Ready` condition since `since`.
fn database_secret(refreshed: i64, ready: &str, since: i64) -> Value {
    json!({
        "apiVersion": "external-secrets.io/v1", "kind": "ExternalSecret",
        "metadata": {"name": "db", "namespace": "payments", "uid": uid(40),
            "creationTimestamp": time_at(-86_400)},
        "spec": {"secretStoreRef": {"name": "vault", "kind": "SecretStore"},
            "target": {"name": "db"}, "refreshInterval": "1h"},
        "status": {"refreshTime": time_at(refreshed), "conditions": [{"type": "Ready",
            "status": ready, "reason": "SecretSynced", "lastTransitionTime": time_at(since)}]},
    })
}

/// The last ESO history event of the channel.
fn last_eso_history(handles: &UiHandles) -> Option<kd_api::charts::EsoHistory> {
    handles
        .events
        .try_iter()
        .filter_map(|message| match message.body {
            Event::EsoHistoryUpdated { history } => Some(*history),
            _ => None,
        })
        .last()
}

#[test]
fn the_external_secret_history_comes_from_the_journal_after_a_restart() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let start = session_start();
    let (mut engine, handles) = engine_on(&path, start);
    let list = [
        es_delta(1, start, DeltaOp::InitStarted, None),
        // Failing for 30 minutes, last synced two hours ago.
        es_delta(
            2,
            start,
            DeltaOp::InitApplied,
            Some(database_secret(-7_200, "False", -1_800)),
        ),
        es_delta(3, start, DeltaOp::InitDone, None),
    ];
    for item in &list {
        engine.apply_delta(item, start);
    }
    engine.tick(start + 1_000);
    let history = last_eso_history(&handles).expect("a history at the first tick");
    let failing: i64 = history.rows[0]
        .hours
        .iter()
        .map(|hour| hour.failing_ms)
        .sum();
    assert_eq!(failing, 30 * MINUTE + 1_000);

    // Synced again ten minutes later.
    let synced_at = start + 10 * MINUTE;
    engine.apply_delta(
        &es_delta(
            4,
            synced_at,
            DeltaOp::Applied,
            Some(database_secret(600, "True", 600)),
        ),
        synced_at,
    );
    engine.publish(synced_at + 1_000);
    drop(engine);

    // Reopened two hours later: the failure and both syncs are still there.
    let reopened_at = start + 2 * HOUR;
    let (mut engine, handles) = engine_on(&path, reopened_at);
    assert_eq!(engine.eso_history_index().len(), 1);
    engine.tick(reopened_at);
    let history = last_eso_history(&handles).expect("a history");
    assert_eq!(history.rows.len(), 1);
    let hours = &history.rows[0].hours;
    let failing: i64 = hours.iter().map(|hour| hour.failing_ms).sum();
    let succeeded: u32 = hours.iter().map(|hour| hour.succeeded).sum();
    assert_eq!(
        failing,
        40 * MINUTE,
        "from 30 minutes before the start to the sync"
    );
    assert_eq!(succeeded, 2);
    assert_eq!(history.covered_ms.len(), 24);
    assert_eq!(history.at, reopened_at);

    // Nothing changed: the next minute sends the same history again only if it moved.
    engine.tick(reopened_at + 2_000);
    assert!(last_eso_history(&handles).is_none());
}
