//! Journal volume: 24 simulated hours at 10 tracked changes per second
//! (864 000 changes), written through the store batches, must stay near 100 bytes per
//! diff and far below the 500 MB cap of a partition. About 7 s in a
//! debug build.

use kd_api::rows::ReadyCount;
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_core::model::ConditionStatus;
use kd_core::model::pod::PodPhase;
use kd_core::store::{SnapshotBatch, SnapshotStore, TrackedChange};

const START: UnixMillis = 1_763_107_200_000;
const CHANGES_PER_SECOND: u32 = 10;
const SECONDS_PER_HOUR: u32 = 3_600;
/// The size cap of one partition.
const PARTITION_CAP_BYTES: u64 = 500 * 1024 * 1024;
/// The expected size of one diff: about 100 bytes.
const DIFF_BUDGET_BYTES: f64 = 100.0;
/// One flush per simulated minute keeps the test fast; the size of a row does not depend
/// on the size of its batch.
const SECONDS_PER_BATCH: u32 = 60;

/// The `index`-th change of the stream: 7 Pod changes for 3 ExternalSecret changes,
/// spread over 2 000 Pods and 500 ExternalSecrets with realistic names.
fn change(index: u32, at: UnixMillis) -> (ObjectKey, TrackedChange) {
    let namespace = format!("team-{:02}", index % 40);
    if index % 10 < 7 {
        let name = format!("checkout-api-7d9f8c6b5-{:05}", index % 2_000);
        let change = TrackedChange::PodChanged {
            phase: Some(PodPhase::Running),
            reason: None,
            ready: ReadyCount {
                ready: index % 3,
                total: 2,
            },
            restarts: index % 50,
        };
        (ObjectKey::namespaced(Kind::Pod, &namespace, &name), change)
    } else {
        let name = format!("payments-db-credentials-{:03}", index % 500);
        let change = if index.is_multiple_of(4) {
            TrackedChange::ReadyChanged {
                status: ConditionStatus::False,
                since: at,
            }
        } else {
            TrackedChange::Refreshed { refresh_time: at }
        };
        let key = ObjectKey::namespaced(Kind::ExternalSecret, &namespace, &name);
        (key, change)
    }
}

/// What a simulation wrote.
struct Volume {
    changes: u32,
    diff_bytes: usize,
    file_bytes: u64,
}

impl Volume {
    fn average_diff_bytes(&self) -> f64 {
        self.diff_bytes as f64 / f64::from(self.changes)
    }

    fn bytes_per_change(&self) -> f64 {
        self.file_bytes as f64 / f64::from(self.changes)
    }
}

/// Runs a query that returns one integer.
fn query_number(store: &SnapshotStore, sql: &str) -> i64 {
    store
        .connection()
        .query_row(sql, [], |row| row.get(0))
        .expect("an integer")
}

/// Writes `seconds` of changes into a store file, then measures it after a checkpoint.
fn simulate(seconds: u32) -> Volume {
    let directory = tempfile::tempdir().expect("a temporary folder");
    let path = directory.path().join("partition.sqlite");
    let mut store = SnapshotStore::open(&path).expect("a new store");
    let mut batch = SnapshotBatch::new();
    let mut diff_bytes = 0;
    let mut index = 0;
    let mut at = START;
    for second in 0..seconds {
        at = START + i64::from(second) * 1_000;
        for _ in 0..CHANGES_PER_SECOND {
            let (key, change) = change(index, at);
            let diff = serde_json::to_string(&change).expect("a diff");
            diff_bytes += diff.len();
            batch.push_journal(key, at, change);
            index += 1;
        }
        if (second + 1) % SECONDS_PER_BATCH == 0 {
            batch.flush(&mut store, at).expect("a written batch");
        }
    }
    batch.flush(&mut store, at).expect("a written batch");
    store.checkpoint().expect("a checkpoint");
    assert_eq!(
        query_number(&store, "SELECT COUNT(*) FROM journal"),
        i64::from(index)
    );
    let page_count = query_number(&store, "PRAGMA page_count");
    let page_size = query_number(&store, "PRAGMA page_size");
    Volume {
        changes: index,
        diff_bytes,
        file_bytes: u64::try_from(page_count * page_size).expect("a positive size"),
    }
}

#[test]
fn twenty_four_simulated_hours_stay_below_the_partition_cap() {
    let volume = simulate(24 * SECONDS_PER_HOUR);

    assert_eq!(volume.changes, CHANGES_PER_SECOND * 24 * SECONDS_PER_HOUR);
    assert!(
        volume.average_diff_bytes() <= DIFF_BUDGET_BYTES,
        "{} bytes per diff",
        volume.average_diff_bytes()
    );
    assert!(
        volume.file_bytes < PARTITION_CAP_BYTES / 2,
        "{} bytes for 24 h ({} bytes per change)",
        volume.file_bytes,
        volume.bytes_per_change()
    );
}
