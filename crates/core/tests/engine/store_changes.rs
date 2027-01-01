//! The records of the page "What changed" in the store: they survive a restart, a file of
//! the app 0.4.0 is read and keeps its journal, and what a newer app wrote is skipped.

use kd_api::changes::GapReason;
use kd_api::rows::ReadyCount;
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_core::changes::{ChangeRecord, ChangeWrites, RecordEnd, Recorded, WatchedSpan};
use kd_core::model::ConditionStatus;
use kd_core::store::{OverviewHistory, Sample, SnapshotBatch, SnapshotStore, TrackedChange};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// 2025-12-25 13:00 UTC.
const NOW: UnixMillis = 1_766_667_600_000;

fn external_secret(name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::ExternalSecret, "checkout", name)
}

fn record(id: u64, at: UnixMillis, change: Recorded) -> ChangeRecord {
    ChangeRecord {
        id,
        at,
        exact: true,
        object: external_secret("db"),
        kind: "ExternalSecret".to_string(),
        deploys_to: None,
        change,
    }
}

/// A file as the app 0.4.0 leaves it: a journal and the minutes of the overview, and no
/// table of the changes.
fn file_of_0_4_0(path: &std::path::Path) {
    let mut store = SnapshotStore::open(path).expect("store");
    let mut batch = SnapshotBatch::new();
    let ready = |status, since| TrackedChange::ReadyChanged { status, since };
    for (name, at, change) in [
        (
            "db",
            NOW - 8 * DAY,
            ready(ConditionStatus::True, NOW - 8 * DAY),
        ),
        ("old", NOW - DAY, TrackedChange::Deleted),
        // Never ready: an issue, not a change.
        ("new", NOW - DAY, ready(ConditionStatus::False, NOW - DAY)),
        (
            "db",
            NOW - 3 * HOUR,
            ready(ConditionStatus::False, NOW - 3 * HOUR - 5_000),
        ),
        (
            "db",
            NOW - 2 * HOUR,
            ready(ConditionStatus::True, NOW - 2 * HOUR),
        ),
    ] {
        batch.push_journal(external_secret(name), at, change);
    }
    let pod = TrackedChange::PodChanged {
        phase: None,
        reason: None,
        ready: ReadyCount::default(),
        restarts: 3,
    };
    batch.push_journal(
        ObjectKey::namespaced(Kind::Pod, "checkout", "api-0"),
        NOW - HOUR,
        pod,
    );
    batch.flush(&mut store, NOW - HOUR).expect("written");
    let mut history = OverviewHistory::new();
    for minute in (0..=30).chain(60..=90) {
        let at = NOW - 2 * HOUR + minute * MINUTE;
        let change = history.record_minute(at, Sample::default(), at);
        store.write_overview(Some(&change), None).expect("overview");
    }
}

#[test]
fn a_file_of_0_4_0_is_read_and_its_external_secrets_are_taken_over() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    file_of_0_4_0(&path);

    let mut store = SnapshotStore::open(&path).expect("a file of 0.4.0 opens");
    let journal = store.read_journal().expect("journal");
    assert_eq!(journal.len(), 6);
    let loaded = store.load_changes(NOW).expect("changes");
    assert_eq!(loaded.external_secrets_only_before, Some(NOW));
    let told: Vec<_> = loaded
        .records
        .iter()
        .map(|record| (record.object.name.as_str(), record.at, &record.change))
        .collect();
    let failed = Recorded::NotReady {
        reason: None,
        end: Some(RecordEnd {
            at: NOW - 2 * HOUR,
            exact: true,
            recovered: true,
        }),
    };
    let deleted = Recorded::Deleted {
        count: 1,
        names: vec!["old".to_string()],
        last: NOW - DAY,
    };
    assert_eq!(
        told,
        [
            ("old", NOW - DAY, &deleted),
            ("db", NOW - 3 * HOUR - 5_000, &failed),
        ]
    );
    // The two times it was watched, with the half hour between them.
    let spans: Vec<_> = loaded
        .spans
        .iter()
        .map(|span| (span.from, span.to))
        .collect();
    assert_eq!(
        spans,
        [
            (NOW - 2 * HOUR, NOW - 2 * HOUR + 31 * MINUTE),
            (NOW - HOUR, NOW - HOUR + 31 * MINUTE),
        ]
    );

    // Once only, and the journal is as it was.
    drop(store);
    let mut store = SnapshotStore::open(&path).expect("store");
    assert_eq!(store.load_changes(NOW + HOUR).expect("changes"), loaded);
    assert_eq!(store.read_journal().expect("journal"), journal);
}

#[test]
fn an_older_app_still_opens_a_file_with_the_changes() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let mut store = SnapshotStore::open(&path).expect("store");
    store.load_changes(NOW).expect("changes");
    let version: u32 = store
        .connection()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("user_version");
    // The version 0.4.0 supports: it refuses a file with a newer one.
    assert_eq!(version, 3);
}

#[test]
fn the_records_survive_a_restart_and_unknown_ones_are_skipped() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("partition.sqlite");
    let mut store = SnapshotStore::open(&path).expect("store");
    assert_eq!(
        store.load_changes(NOW).expect("changes"),
        Default::default()
    );
    let open = Recorded::NotReady {
        reason: Some("SecretSyncedError".to_string()),
        end: None,
    };
    let version = Recorded::Version {
        number: Some(12),
        image: Some("api:2".to_string()),
        before: None,
    };
    let span = |from, to| WatchedSpan {
        from,
        to,
        after: GapReason::Offline,
    };
    let write = |records: Vec<ChangeRecord>, removed, span| ChangeWrites {
        records,
        removed,
        spans: vec![span],
        spans_before: None,
        baselines: Some("{}".to_string()),
    };
    let first = write(
        vec![record(1, NOW, version.clone()), record(2, NOW, open)],
        vec![],
        span(NOW, NOW),
    );
    store.write_changes(&first).expect("written");
    let closed = Recorded::NotReady {
        reason: Some("SecretSyncedError".to_string()),
        end: Some(RecordEnd {
            at: NOW + MINUTE,
            exact: true,
            recovered: true,
        }),
    };
    let second = write(
        vec![record(2, NOW, closed.clone()), record(3, NOW, version)],
        vec![1],
        span(NOW, NOW + MINUTE),
    );
    store.write_changes(&second).expect("written");
    store
        .connection()
        .execute_batch(
            r#"INSERT INTO change_record (id, record) VALUES (9, '{"id":9,"what":"later"}');"#,
        )
        .expect("a row of a newer app");
    drop(store);

    let mut store = SnapshotStore::open(&path).expect("store");
    let loaded = store.load_changes(NOW + HOUR).expect("changes");
    let ids: Vec<u64> = loaded.records.iter().map(|record| record.id).collect();
    assert_eq!(ids, [2, 3]);
    assert_eq!(loaded.records[0].change, closed);
    assert_eq!(loaded.spans, [span(NOW, NOW + MINUTE)]);
    assert_eq!(loaded.baselines.as_deref(), Some("{}"));
}
