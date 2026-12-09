//! SQLite snapshot store: read back after a restart, pragmas, file permissions, newer
//! schema, corrupt file, and a raw byte scan for witness values.

mod common;

use std::path::{Path, PathBuf};

use kd_api::codes::param;
use kd_api::{Code, Freshness, Kind, ObjectKey, Scope, UnixMillis};
use kd_core::model::{ConditionStatus, Pod, State, StateFixture};
use kd_core::store::{
    JOURNAL_SIZE_LIMIT_BYTES, JournalEntry, SCHEMA_VERSION, SnapshotBatch, SnapshotChange,
    SnapshotStore, StoreError, TrackedChange, open_or_recover,
};

const SAVED_AT: UnixMillis = 1_763_107_200_000;
const CHANGED_AT: UnixMillis = SAVED_AT + 60_000;
const NOW: UnixMillis = SAVED_AT + 120_000;

/// Plain and base64 forms of the leak witness (tests/fixtures/README.md).
const WITNESSES: [&str; 2] = ["kd-witness", "a2Qtd2l0bmVzcw=="];

/// A label value that is stored on purpose: proves that the byte scan sees the payloads.
const CONTROL: &str = "kd-control-label";

/// One object of every stored kind. Raw messages carry witness values in token-like
/// forms (Bearer, JWT, `ya29.`, PEM); `RawMessage` redacts them before they reach the
/// model, so they must never reach the store files.
const STATE_YAML: &str = r#"
pods:
  - meta:
      name: api-0
      namespace: payments
      uid: 0f8e6a1c-3b2d-4c5e-9f10-a1b2c3d4e5f6
      labels: {app: api, team: kd-control-label}
      created_at: 1763100000000
    node_name: kwok-node-0
    phase: Running
    containers:
      - name: api
        env_key_refs:
          - {kind: secret, name: db, key: user}
    container_statuses:
      - {name: api, ready: true, restart_count: 0, state: running}
  - meta: {name: api-1, namespace: payments, created_at: 1763100000000}
    phase: Pending
    container_statuses:
      - name: api
        state:
          waiting:
            reason: CreateContainerConfigError
            message: "login failed with Bearer kd-witness"
external_secrets:
  - meta: {name: db, namespace: payments}
    store_ref: {kind: SecretStore, name: vault}
    data:
      - {secret_key: user, remote_key: db/user}
    status:
      conditions:
        - condition_type: Ready
          status: "False"
          reason: SecretSyncedError
          message: "token eyJhbGciOiJub25lIn0.a2Qtd2l0bmVzcw==.c2lnbmF0dXJl rejected"
          last_transition_at: 1763106000000
secret_stores:
  - meta: {name: vault, namespace: payments}
    provider: vault
    conditions:
      - condition_type: Ready
        status: "False"
        message: "client error ya29.a2Qtd2l0bmVzcw"
  - meta: {name: shared}
    scope: cluster
    provider: fake
secrets:
  - meta: {name: db, namespace: payments}
    keys: {known: [user]}
config_maps:
  - meta: {name: settings, namespace: payments}
    keys: {known: [mode]}
events:
  - meta: {name: api-1.17f, namespace: payments}
    involved: {kind: Pod, namespace: payments, name: api-1}
    event_type: Warning
    reason: Failed
    message: "bad key -----BEGIN PRIVATE KEY-----\nkd-witness\n-----END PRIVATE KEY----- in volume"
    count: 3
    last_at: 1763106000000
freshness:
  - {kind: Pod, freshness: {state: live}}
"#;

fn sample_state() -> State {
    let fixture: StateFixture = serde_saphyr::from_str(STATE_YAML).expect("valid state YAML");
    fixture.into_state()
}

fn pod_key(name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", name)
}

fn config_map_key() -> ObjectKey {
    ObjectKey::namespaced(Kind::ConfigMap, "payments", "settings")
}

/// The changes applied after the first save: api-0 restarted, api-2 appeared, the
/// ConfigMap was deleted.
fn later_changes(state: &State) -> Vec<SnapshotChange> {
    let mut restarted = state.pods[&pod_key("api-0")].clone();
    restarted.container_statuses[0].restart_count = 1;
    let mut new_pod: Pod = restarted.clone();
    new_pod.meta.name = "api-2".into();
    vec![
        SnapshotChange::Upsert(restarted.into()),
        SnapshotChange::Upsert(new_pod.into()),
        SnapshotChange::Delete(config_map_key()),
    ]
}

fn store_path(directory: &tempfile::TempDir) -> PathBuf {
    directory.path().join("partition.sqlite")
}

fn cluster_scope(kind: Kind) -> Scope {
    Scope {
        kind,
        namespace: None,
    }
}

fn namespace_scope(kind: Kind, namespace: &str) -> Scope {
    Scope {
        kind,
        namespace: Some(namespace.to_string()),
    }
}

#[test]
fn snapshot_is_read_back_after_reopening_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    let state = sample_state();
    let changes = later_changes(&state);
    {
        let mut store = SnapshotStore::open(&path).unwrap();
        store.save_state(&state, SAVED_AT).unwrap();
        store.apply(&changes, CHANGED_AT).unwrap();
    }

    let store = SnapshotStore::open(&path).unwrap();
    let loaded = store.load_state().unwrap();

    let mut expected = state.clone();
    for change in changes {
        match change {
            SnapshotChange::Upsert(object) => {
                let pod = match object {
                    kd_core::store::StoredObject::Pod(pod) => *pod,
                    other => panic!("unexpected {other:?}"),
                };
                expected.upsert_pod(pod);
            }
            SnapshotChange::Delete(key) => {
                expected.remove(&key);
            }
        }
    }
    // Every kind that has objects is cached at kind level; the Pod watch was live.
    expected.freshness.clear();
    let cached = Freshness::Cache { at: CHANGED_AT };
    let kinds = [
        Kind::Pod,
        Kind::ExternalSecret,
        Kind::SecretStore,
        Kind::ClusterSecretStore,
        Kind::Secret,
        Kind::Event,
    ];
    for kind in kinds {
        expected.set_freshness(cluster_scope(kind), cached.clone());
    }

    assert_eq!(loaded.taken_at, Some(CHANGED_AT));
    assert_eq!(loaded.state, expected);
    assert_eq!(store.object_count().unwrap(), 8);
    assert_eq!(
        loaded.state.pods[&pod_key("api-0")].container_statuses[0].restart_count,
        1
    );
    assert!(!loaded.state.contains(&config_map_key()));
    assert_eq!(
        loaded
            .state
            .freshness_for(Kind::ConfigMap, Some("payments")),
        Freshness::Untracked
    );
}

#[test]
fn tracked_scopes_come_back_cached_even_when_empty() {
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    let mut state = sample_state();
    // Every ExternalSecret of billing was deleted while its watch was live.
    state.set_freshness(
        namespace_scope(Kind::ExternalSecret, "billing"),
        Freshness::Live,
    );
    // The ExternalSecret watch of payments stopped answering 5 minutes before the save.
    let last_proof = SAVED_AT - 300_000;
    state.set_freshness(
        namespace_scope(Kind::ExternalSecret, "payments"),
        Freshness::PossiblyStale { last_proof },
    );
    // ConfigMaps are watched in payments only, and forbidden in billing.
    state.set_freshness(
        namespace_scope(Kind::ConfigMap, "payments"),
        Freshness::Live,
    );
    state.set_freshness(
        namespace_scope(Kind::ConfigMap, "billing"),
        Freshness::Forbidden { at: SAVED_AT },
    );
    {
        let mut store = SnapshotStore::open(&path).unwrap();
        store.save_state(&state, SAVED_AT).unwrap();
    }

    let loaded = SnapshotStore::open(&path).unwrap().load_state().unwrap();

    let freshness = |kind, namespace| loaded.state.freshness_for(kind, namespace);
    let saved = Freshness::Cache { at: SAVED_AT };
    assert_eq!(freshness(Kind::ExternalSecret, Some("billing")), saved);
    assert_eq!(
        freshness(Kind::ExternalSecret, Some("payments")),
        Freshness::Cache { at: last_proof }
    );
    assert_eq!(freshness(Kind::Pod, Some("payments")), saved);
    assert_eq!(freshness(Kind::ConfigMap, Some("payments")), saved);
    // Forbidden is not tracked, and every ConfigMap is in a tracked scope: no kind-level
    // cache hides it.
    assert_eq!(
        freshness(Kind::ConfigMap, Some("billing")),
        Freshness::Untracked
    );
    // Secrets have objects but no tracked scope: cached at kind level.
    assert_eq!(freshness(Kind::Secret, Some("payments")), saved);
    assert_eq!(freshness(Kind::Secret, Some("billing")), saved);
}

#[test]
fn a_live_watch_after_a_restart_replaces_the_cached_freshness() {
    let mut store = SnapshotStore::open_in_memory().unwrap();
    store.save_state(&sample_state(), SAVED_AT).unwrap();
    let mut state = store.load_state().unwrap().state;
    let saved = Freshness::Cache { at: SAVED_AT };
    assert_eq!(state.freshness_for(Kind::Pod, Some("payments")), saved);

    // The cluster-wide Pod watch completes its list: every namespace is live at once.
    state.set_freshness(cluster_scope(Kind::Pod), Freshness::Live);
    assert_eq!(
        state.freshness_for(Kind::Pod, Some("payments")),
        Freshness::Live
    );
    // A per-namespace watch overrides the kind level for its own namespace only.
    state.set_freshness(
        namespace_scope(Kind::ExternalSecret, "payments"),
        Freshness::Live,
    );
    assert_eq!(
        state.freshness_for(Kind::ExternalSecret, Some("payments")),
        Freshness::Live
    );
    assert_eq!(
        state.freshness_for(Kind::ExternalSecret, Some("billing")),
        saved
    );
}

#[test]
fn batches_keep_the_freshness_of_scopes() {
    let mut store = SnapshotStore::open_in_memory().unwrap();
    let mut batch = SnapshotBatch::new();
    batch.set_freshness(
        namespace_scope(Kind::ExternalSecret, "billing"),
        Freshness::Live,
    );
    batch.set_freshness(namespace_scope(Kind::Secret, "billing"), Freshness::Live);
    batch.flush(&mut store, SAVED_AT).unwrap();
    // RBAC lost on Secrets: the scope is no longer tracked.
    batch.set_freshness(
        namespace_scope(Kind::Secret, "billing"),
        Freshness::Forbidden { at: CHANGED_AT },
    );
    batch.flush(&mut store, CHANGED_AT).unwrap();

    let state = store.load_state().unwrap().state;

    // Live at the last write: dated by the snapshot time.
    assert_eq!(
        state.freshness_for(Kind::ExternalSecret, Some("billing")),
        Freshness::Cache { at: CHANGED_AT }
    );
    assert_eq!(
        state.freshness_for(Kind::Secret, Some("billing")),
        Freshness::Untracked
    );
}

#[test]
fn an_empty_store_loads_an_empty_state_without_time() {
    let directory = tempfile::tempdir().unwrap();
    let store = SnapshotStore::open(&store_path(&directory)).unwrap();
    let loaded = store.load_state().unwrap();
    assert_eq!(loaded.taken_at, None);
    assert_eq!(loaded.state, State::new());
}

#[test]
fn a_new_file_uses_wal_incremental_vacuum_and_the_schema_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    drop(SnapshotStore::open(&path).unwrap());

    let store = SnapshotStore::open(&path).unwrap();
    let connection = store.connection();
    let pragma = |name: &str| -> String {
        connection
            .query_row(&format!("PRAGMA {name}"), [], |row| {
                row.get::<_, rusqlite::types::Value>(0)
            })
            .map(|value| match value {
                rusqlite::types::Value::Integer(number) => number.to_string(),
                rusqlite::types::Value::Text(text) => text,
                other => format!("{other:?}"),
            })
            .unwrap()
    };
    assert_eq!(pragma("journal_mode"), "wal");
    // 2 = INCREMENTAL.
    assert_eq!(pragma("auto_vacuum"), "2");
    assert_eq!(pragma("user_version"), SCHEMA_VERSION.to_string());
    assert_eq!(
        pragma("journal_size_limit"),
        JOURNAL_SIZE_LIMIT_BYTES.to_string()
    );
    store.quick_check().unwrap();
    store.checkpoint().unwrap();
}

#[cfg(unix)]
#[test]
fn store_files_are_readable_by_the_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    let mut store = SnapshotStore::open(&path).unwrap();
    store.save_state(&sample_state(), SAVED_AT).unwrap();

    let wal = directory.path().join("partition.sqlite-wal");
    let shm = directory.path().join("partition.sqlite-shm");
    assert!(wal.exists(), "the WAL file exists while the store is open");
    for file in [&path, &wal, &shm] {
        assert_eq!(mode(file), 0o600, "{}", file.display());
    }

    // A file left with wider permissions is restricted on open.
    let other = directory.path().join("other.sqlite");
    std::fs::write(&other, b"").unwrap();
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o644)).unwrap();
    drop(SnapshotStore::open(&other).unwrap());
    assert_eq!(mode(&other), 0o600);
}

/// Writes a SQLite file with a schema version from the future.
fn write_future_store(path: &Path) {
    let connection = rusqlite::Connection::open(path).expect("open a SQLite file");
    connection
        .execute_batch(
            "CREATE TABLE future (value TEXT);
             INSERT INTO future VALUES ('written by a newer build');
             PRAGMA user_version = 99;",
        )
        .expect("write a newer schema");
}

#[test]
fn a_newer_schema_opens_in_memory_and_leaves_the_file_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    write_future_store(&path);
    let bytes_before = std::fs::read(&path).unwrap();

    let error = SnapshotStore::open(&path).unwrap_err();
    assert!(
        matches!(
            error,
            StoreError::SchemaNewer {
                found: 99,
                supported: SCHEMA_VERSION
            }
        ),
        "{error:?}"
    );

    let mut opened = open_or_recover(&path, NOW).unwrap();
    assert!(opened.store.is_in_memory());
    let notice = opened.notice.expect("a notice");
    assert_eq!(notice.code, Code::StoreSchemaNewer);
    assert_eq!(notice.params[param::FROM_VERSION], "99");
    assert_eq!(notice.params[param::TO_VERSION], SCHEMA_VERSION.to_string());

    // The memory store works, and the file is never written.
    opened.store.save_state(&sample_state(), SAVED_AT).unwrap();
    assert_eq!(opened.store.object_count().unwrap(), 8);
    drop(opened.store);
    assert_eq!(std::fs::read(&path).unwrap(), bytes_before);
    assert!(!directory.path().join("partition.sqlite-wal").exists());
}

#[test]
fn a_corrupt_file_is_renamed_and_rebuilt() {
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    let garbage = b"this is not a sqlite database ".repeat(200);
    std::fs::write(&path, &garbage).unwrap();
    assert!(matches!(
        SnapshotStore::open(&path),
        Err(StoreError::Corrupt)
    ));

    let mut opened = open_or_recover(&path, NOW).unwrap();

    let corrupt_copy = directory
        .path()
        .join(format!("partition.sqlite.corrupt-{NOW}"));
    let notice = opened.notice.expect("a notice");
    assert_eq!(notice.code, Code::StoreCorruptRebuilt);
    assert_eq!(
        notice.params[param::PATH],
        corrupt_copy.display().to_string()
    );
    assert_eq!(std::fs::read(&corrupt_copy).unwrap(), garbage);
    assert!(!opened.store.is_in_memory());
    assert_eq!(opened.store.load_state().unwrap().taken_at, None);
    opened.store.save_state(&sample_state(), SAVED_AT).unwrap();
    drop(opened.store);
    let reopened = SnapshotStore::open(&path).unwrap();
    assert_eq!(reopened.object_count().unwrap(), 8);
}

#[test]
fn a_store_found_corrupt_later_is_renamed_and_rebuilt() {
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    let mut store = SnapshotStore::open(&path).unwrap();
    store.save_state(&sample_state(), SAVED_AT).unwrap();

    let opened = store.rebuild_after_corruption(NOW).unwrap();

    assert_eq!(
        opened.notice.map(|notice| notice.code),
        Some(Code::StoreCorruptRebuilt)
    );
    assert_eq!(opened.store.object_count().unwrap(), 0);
    let copy = directory
        .path()
        .join(format!("partition.sqlite.corrupt-{NOW}"));
    let copy_store = SnapshotStore::open(&copy).unwrap();
    assert_eq!(copy_store.object_count().unwrap(), 8);
}

#[test]
fn a_payload_that_does_not_decode_reports_its_row() {
    let mut store = SnapshotStore::open_in_memory().unwrap();
    let state = sample_state();
    let pods: Vec<SnapshotChange> = state
        .pods
        .values()
        .cloned()
        .map(|pod| SnapshotChange::Upsert(pod.into()))
        .collect();
    store.apply(&pods, SAVED_AT).unwrap();
    store
        .connection()
        .execute(
            r#"UPDATE snapshot SET payload = '{"kind":"pod","object":{"meta":{"name":3}}}'
               WHERE name = 'api-1'"#,
            [],
        )
        .unwrap();

    let error = store.load_state().unwrap_err();

    assert!(
        matches!(&error, StoreError::InvalidPayload { line: 2, json_path } if json_path == "object.meta.name"),
        "{error:?}"
    );
    assert_eq!(error.code(), Code::StorePayloadInvalid);
}

#[test]
fn journal_table_reads_back_in_seq_order() {
    // Six changes of three ExternalSecrets and a Pod, as the engine pushes them.
    let es = |name: &str| ObjectKey::namespaced(Kind::ExternalSecret, "payments", name);
    let changes = [
        (
            es("db-creds"),
            TrackedChange::Refreshed {
                refresh_time: 1_000,
            },
        ),
        (
            es("api-token"),
            TrackedChange::ReadyChanged {
                status: ConditionStatus::False,
                since: 1_500,
            },
        ),
        (
            es("db-creds"),
            TrackedChange::Refreshed {
                refresh_time: 2_000,
            },
        ),
        (
            ObjectKey::namespaced(Kind::Pod, "payments", "checkout-0"),
            TrackedChange::PodChanged {
                phase: None,
                reason: None,
                ready: kd_api::rows::ReadyCount { ready: 0, total: 1 },
                restarts: 2,
            },
        ),
        (es("cache"), TrackedChange::Deleted),
        (
            es("api-token"),
            TrackedChange::Refreshed {
                refresh_time: 3_000,
            },
        ),
    ];
    let entries: Vec<JournalEntry> = changes
        .into_iter()
        .enumerate()
        .map(|(index, (key, change))| JournalEntry {
            seq: 0,
            at_ms: 1_000 * (index as i64 + 1),
            key,
            change,
        })
        .collect();
    let mut store = SnapshotStore::open_in_memory().unwrap();
    let mut batch = SnapshotBatch::new();
    for entry in &entries {
        batch.push_journal(entry.key.clone(), entry.at_ms, entry.change.clone());
    }

    assert_eq!(batch.flush(&mut store, NOW).unwrap(), 6);

    // The store gives the `seq` values, in push order.
    let read_back = store.read_journal().unwrap();
    let seqs: Vec<u64> = read_back.iter().map(|entry| entry.seq).collect();
    assert_eq!(seqs, vec![1, 2, 3, 4, 5, 6]);
    for (stored, pushed) in read_back.iter().zip(&entries) {
        assert_eq!(stored.at_ms, pushed.at_ms);
        assert_eq!(stored.key, pushed.key);
        assert_eq!(stored.change, pushed.change);
    }
}

#[test]
fn journal_seq_is_never_reused_after_a_purge() {
    let mut store = SnapshotStore::open_in_memory().unwrap();
    let key = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db");
    let mut batch = SnapshotBatch::new();
    batch.push_journal(key.clone(), 1, TrackedChange::Refreshed { refresh_time: 1 });
    batch.push_journal(key.clone(), 2, TrackedChange::Refreshed { refresh_time: 2 });
    batch.flush(&mut store, 2).unwrap();
    store
        .connection()
        .execute("DELETE FROM journal", [])
        .unwrap();

    batch.push_journal(key, 3, TrackedChange::Deleted);
    batch.flush(&mut store, 3).unwrap();

    let seqs: Vec<u64> = store
        .read_journal()
        .unwrap()
        .iter()
        .map(|entry| entry.seq)
        .collect();
    assert_eq!(seqs, vec![3]);
}

#[test]
fn a_batch_writes_snapshot_and_journal_together_or_not_at_all() {
    let mut store = SnapshotStore::open_in_memory().unwrap();
    let state = sample_state();
    let pod = state.pods[&pod_key("api-0")].clone();
    let mut batch = SnapshotBatch::new();
    batch.push(SnapshotChange::Upsert(pod.clone().into()));
    batch.set_freshness(cluster_scope(Kind::Pod), Freshness::Live);
    batch.push_journal(
        pod_key("api-0"),
        CHANGED_AT,
        TrackedChange::of_pod(None, &pod).unwrap(),
    );
    // Make the journal write fail: nothing of the batch may be written.
    store
        .connection()
        .execute("DROP TABLE journal", [])
        .unwrap();

    assert!(batch.flush(&mut store, CHANGED_AT).is_err());

    assert_eq!(batch.len(), 3, "the batch stays pending");
    assert_eq!(store.object_count().unwrap(), 0);
    let loaded = store.load_state().unwrap();
    assert_eq!(loaded.taken_at, None);
    assert_eq!(
        loaded.state.freshness_for(Kind::Pod, None),
        Freshness::Untracked
    );
}

/// Every file of the store folder: the file, `-wal`, `-shm` and `.corrupt-*` copies.
fn store_files(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .expect("store folder")
        .map(|entry| entry.expect("folder entry").path())
        .collect()
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

/// Scans the raw bytes of every file; returns whether the control label was seen.
fn scan_files(directory: &Path) -> bool {
    let mut control_seen = false;
    for file in store_files(directory) {
        let bytes = std::fs::read(&file).expect("store file");
        for witness in WITNESSES {
            assert!(
                !contains(&bytes, witness),
                "{witness} found in {}",
                file.display()
            );
        }
        control_seen |= contains(&bytes, CONTROL);
    }
    control_seen
}

#[test]
fn store_files_never_contain_witness_values() {
    let directory = tempfile::tempdir().unwrap();
    let path = store_path(&directory);
    let state = sample_state();
    let mut store = SnapshotStore::open(&path).unwrap();
    store.save_state(&state, SAVED_AT).unwrap();
    let mut batch = SnapshotBatch::new();
    for change in later_changes(&state) {
        batch.push(change);
    }
    batch.push_journal(
        ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db"),
        CHANGED_AT,
        TrackedChange::ReadyChanged {
            status: ConditionStatus::False,
            since: CHANGED_AT,
        },
    );
    batch.flush(&mut store, CHANGED_AT).unwrap();

    // Every row, one by one.
    let mut statement = store
        .connection()
        .prepare("SELECT payload FROM snapshot UNION ALL SELECT diff FROM journal")
        .unwrap();
    let rows: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    drop(statement);
    assert_eq!(rows.len(), 9);
    for row in &rows {
        for witness in WITNESSES {
            assert!(!row.contains(witness), "{witness} in {row}");
        }
    }
    assert!(rows.iter().any(|row| row.contains("[redacted]")));

    // The raw bytes, while the WAL holds the writes, after a checkpoint, and in the
    // corrupt copy.
    assert!(scan_files(directory.path()), "the scan sees the payloads");
    store.checkpoint().unwrap();
    assert!(scan_files(directory.path()));
    let rebuilt = store.rebuild_after_corruption(NOW).unwrap();
    drop(rebuilt);
    assert!(scan_files(directory.path()));
    assert!(
        store_files(directory.path())
            .iter()
            .any(|file| file.to_string_lossy().contains(".corrupt-"))
    );
}
