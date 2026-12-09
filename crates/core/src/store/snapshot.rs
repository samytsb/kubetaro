//! The materialized snapshot: the current state of every object and the freshness of
//! every tracked scope, read alone by the first display, plus the
//! journal table of tracked changes. A [`SnapshotBatch`] writes all three in one
//! transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kd_api::{Freshness, Kind, ObjectKey, Scope, UnixMillis};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::error::StoreError;
use super::journal::{JournalEntry, TrackedChange};
use super::sqlite;
use crate::model::event::kind_from_name;
use crate::model::wire::from_json;
use crate::model::{
    ConfigMapMeta, EventCompact, ExternalSecret, Meta, Pod, SecretMeta, SecretStore, State,
};

/// One object as stored: the serde form of its model type, tagged by kind.
/// Variants are boxed so that the enum stays small.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "object", rename_all = "snake_case")]
pub enum StoredObject {
    /// A Pod.
    Pod(Box<Pod>),
    /// An ExternalSecret.
    ExternalSecret(Box<ExternalSecret>),
    /// A SecretStore or ClusterSecretStore.
    SecretStore(Box<SecretStore>),
    /// A Secret (metadata only).
    Secret(Box<SecretMeta>),
    /// A ConfigMap (metadata only).
    ConfigMap(Box<ConfigMapMeta>),
    /// An Event.
    Event(Box<EventCompact>),
}

impl StoredObject {
    /// The key of the object.
    pub fn key(&self) -> ObjectKey {
        self.borrowed().key()
    }

    fn borrowed(&self) -> BorrowedObject<'_> {
        match self {
            StoredObject::Pod(pod) => BorrowedObject::Pod(pod),
            StoredObject::ExternalSecret(external_secret) => {
                BorrowedObject::ExternalSecret(external_secret)
            }
            StoredObject::SecretStore(store) => BorrowedObject::SecretStore(store),
            StoredObject::Secret(secret) => BorrowedObject::Secret(secret),
            StoredObject::ConfigMap(config_map) => BorrowedObject::ConfigMap(config_map),
            StoredObject::Event(event) => BorrowedObject::Event(event),
        }
    }

    /// Moves the object into `state`.
    fn insert_into(self, state: &mut State) {
        match self {
            StoredObject::Pod(pod) => state.upsert_pod(*pod),
            StoredObject::ExternalSecret(external_secret) => {
                state.upsert_external_secret(*external_secret)
            }
            StoredObject::SecretStore(store) => state.upsert_secret_store(*store),
            StoredObject::Secret(secret) => state.upsert_secret(*secret),
            StoredObject::ConfigMap(config_map) => state.upsert_config_map(*config_map),
            StoredObject::Event(event) => state.upsert_event(*event),
        };
    }
}

impl From<Pod> for StoredObject {
    fn from(pod: Pod) -> Self {
        StoredObject::Pod(Box::new(pod))
    }
}

impl From<ExternalSecret> for StoredObject {
    fn from(external_secret: ExternalSecret) -> Self {
        StoredObject::ExternalSecret(Box::new(external_secret))
    }
}

impl From<SecretStore> for StoredObject {
    fn from(store: SecretStore) -> Self {
        StoredObject::SecretStore(Box::new(store))
    }
}

impl From<SecretMeta> for StoredObject {
    fn from(secret: SecretMeta) -> Self {
        StoredObject::Secret(Box::new(secret))
    }
}

impl From<ConfigMapMeta> for StoredObject {
    fn from(config_map: ConfigMapMeta) -> Self {
        StoredObject::ConfigMap(Box::new(config_map))
    }
}

impl From<EventCompact> for StoredObject {
    fn from(event: EventCompact) -> Self {
        StoredObject::Event(Box::new(event))
    }
}

/// A borrowed object, serialized exactly like [`StoredObject`]. It lets
/// [`SnapshotStore::save_state`] write a whole state without cloning it.
#[derive(Serialize)]
#[serde(tag = "kind", content = "object", rename_all = "snake_case")]
enum BorrowedObject<'a> {
    Pod(&'a Pod),
    ExternalSecret(&'a ExternalSecret),
    SecretStore(&'a SecretStore),
    Secret(&'a SecretMeta),
    ConfigMap(&'a ConfigMapMeta),
    Event(&'a EventCompact),
}

impl BorrowedObject<'_> {
    fn meta(&self) -> &Meta {
        match self {
            BorrowedObject::Pod(pod) => &pod.meta,
            BorrowedObject::ExternalSecret(external_secret) => &external_secret.meta,
            BorrowedObject::SecretStore(store) => &store.meta,
            BorrowedObject::Secret(secret) => &secret.meta,
            BorrowedObject::ConfigMap(config_map) => &config_map.meta,
            BorrowedObject::Event(event) => &event.meta,
        }
    }

    fn kind(&self) -> Kind {
        match self {
            BorrowedObject::Pod(_) => Kind::Pod,
            BorrowedObject::ExternalSecret(_) => Kind::ExternalSecret,
            BorrowedObject::SecretStore(store) => store.kind(),
            BorrowedObject::Secret(_) => Kind::Secret,
            BorrowedObject::ConfigMap(_) => Kind::ConfigMap,
            BorrowedObject::Event(_) => Kind::Event,
        }
    }

    fn key(&self) -> ObjectKey {
        self.meta().key(self.kind())
    }
}

/// Every object of a state, borrowed, in key order per kind.
fn objects_of(state: &State) -> impl Iterator<Item = BorrowedObject<'_>> {
    let pods = state.pods.values().map(BorrowedObject::Pod);
    let external_secrets = state
        .external_secrets
        .values()
        .map(BorrowedObject::ExternalSecret);
    let stores = state
        .secret_stores
        .values()
        .map(BorrowedObject::SecretStore);
    let secrets = state.secrets.values().map(BorrowedObject::Secret);
    let config_maps = state.config_maps.values().map(BorrowedObject::ConfigMap);
    let events = state.events.values().map(BorrowedObject::Event);
    pods.chain(external_secrets)
        .chain(stores)
        .chain(secrets)
        .chain(config_maps)
        .chain(events)
}

/// One change to apply to the snapshot. Changes are written in batches (100 ms batches in
/// the engine), each batch in one transaction.
#[derive(Debug, Clone, PartialEq)]
pub enum SnapshotChange {
    /// Inserts or replaces an object.
    Upsert(StoredObject),
    /// Deletes an object.
    Delete(ObjectKey),
}

impl SnapshotChange {
    /// The key of the object this change is about.
    pub fn key(&self) -> ObjectKey {
        match self {
            SnapshotChange::Upsert(object) => object.key(),
            SnapshotChange::Delete(key) => key.clone(),
        }
    }
}

/// A journal entry waiting to be written. The store gives it its `seq` when it writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingJournalEntry {
    received_at: UnixMillis,
    key: ObjectKey,
    change: TrackedChange,
}

/// Everything waiting to be written: object changes, scope freshness changes and journal
/// entries. The engine fills it between two flushes and calls [`SnapshotBatch::flush`]
/// every 100 ms: the store has no timer. A batch is written in one
/// transaction, so the snapshot and the journal always agree, even after a crash.
///
/// Only the last change of each object and of each scope is kept, so a burst of updates
/// of the same Pod costs one row write. Journal entries are all kept, in push order.
#[derive(Debug, Clone, Default)]
pub struct SnapshotBatch {
    objects: BTreeMap<ObjectKey, SnapshotChange>,
    scopes: BTreeMap<Scope, Freshness>,
    journal: Vec<PendingJournalEntry>,
}

impl SnapshotBatch {
    /// An empty batch.
    pub fn new() -> Self {
        SnapshotBatch::default()
    }

    /// Adds an object change; it replaces an earlier change of the same object.
    pub fn push(&mut self, change: SnapshotChange) {
        self.objects.insert(change.key(), change);
    }

    /// Records the new freshness of a scope (the engine calls it whenever it sets the
    /// freshness of a scope in its state). Live, cached and possibly stale scopes are
    /// stored as tracked; any other freshness removes the scope from the snapshot.
    pub fn set_freshness(&mut self, scope: Scope, freshness: Freshness) {
        self.scopes.insert(scope, freshness);
    }

    /// Adds a journal entry: a tracked change of `key` received at `received_at`.
    pub fn push_journal(&mut self, key: ObjectKey, received_at: UnixMillis, change: TrackedChange) {
        self.journal.push(PendingJournalEntry {
            received_at,
            key,
            change,
        });
    }

    /// Number of pending items: objects, scopes and journal entries.
    pub fn len(&self) -> usize {
        self.objects.len() + self.scopes.len() + self.journal.len()
    }

    /// Whether nothing is pending.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Writes everything pending in one transaction and empties the batch. Returns the
    /// number of items written. On failure nothing is written and everything stays
    /// pending.
    pub fn flush(
        &mut self,
        store: &mut SnapshotStore,
        at: UnixMillis,
    ) -> Result<usize, StoreError> {
        let written = self.len();
        store.write_batch(self, at)?;
        *self = SnapshotBatch::new();
        Ok(written)
    }
}

/// How a scope is stored in the `snapshot_scope` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoredScope {
    /// The watch was live at the last write: its data is current as of the snapshot time
    /// (`proof_at` is `NULL`).
    LiveAtLastWrite,
    /// The data is current as of this time only: it was still read from the cache, or it
    /// was possibly stale since this last proof of life.
    CurrentAsOf(UnixMillis),
    /// The scope is not tracked (forbidden, not watched): no row.
    NotTracked,
}

impl StoredScope {
    fn from_freshness(freshness: &Freshness) -> Self {
        match freshness {
            Freshness::Live => StoredScope::LiveAtLastWrite,
            Freshness::Cache { at } => StoredScope::CurrentAsOf(*at),
            Freshness::PossiblyStale { last_proof } => StoredScope::CurrentAsOf(*last_proof),
            Freshness::Forbidden { .. }
            | Freshness::Absent { .. }
            | Freshness::AbsentUnconfirmed { .. }
            | Freshness::Untracked => StoredScope::NotTracked,
        }
    }

    /// The `proof_at` column: `None` (`NULL`) for a scope live at the last write.
    fn proof_at(self) -> Option<UnixMillis> {
        match self {
            StoredScope::CurrentAsOf(at) => Some(at),
            StoredScope::LiveAtLastWrite | StoredScope::NotTracked => None,
        }
    }
}

/// What [`SnapshotStore::load_state`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedSnapshot {
    /// The state read back, with the freshness rule of [`SnapshotStore::load_state`].
    pub state: State,
    /// When the snapshot was last written, `None` for an empty store.
    pub taken_at: Option<UnixMillis>,
}

/// The SQLite snapshot of one partition.
///
/// One row per object, keyed by (kind, namespace, name); the payload is the serde JSON
/// of the model type ([`StoredObject`]), which can never hold a Secret value. The file is
/// not compressed.
#[derive(Debug)]
pub struct SnapshotStore {
    connection: Connection,
    /// The file, `None` in memory-only mode.
    path: Option<PathBuf>,
}

impl SnapshotStore {
    /// Opens (or creates) the store file: mode 0600, WAL mode, `auto_vacuum=INCREMENTAL`
    /// at creation, `journal_size_limit`, schema check against [`super::SCHEMA_VERSION`].
    ///
    /// The schema version of an existing file is read through a read-only connection
    /// before anything else: a file with a newer schema gives [`StoreError::SchemaNewer`]
    /// and is not modified at all (content, WAL and permissions). A file that is not a
    /// SQLite database gives [`StoreError::Corrupt`]. [`super::open_or_recover`] handles
    /// both. The folder must exist.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let connection = sqlite::open_file(path)?;
        Ok(SnapshotStore {
            connection,
            path: Some(path.to_path_buf()),
        })
    }

    /// Opens a store in memory (tests, memory-only mode).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let connection = sqlite::open_memory()?;
        Ok(SnapshotStore {
            connection,
            path: None,
        })
    }

    /// The store file, `None` in memory-only mode.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether the store lives in memory only (nothing survives a restart).
    pub fn is_in_memory(&self) -> bool {
        self.path.is_none()
    }

    /// Writes a batch in one transaction (objects, scopes and journal entries), and
    /// records `at` as the snapshot time. An empty batch writes nothing.
    ///
    /// Journal entries get the next `seq` values, in push order.
    /// [`SnapshotBatch::flush`] calls it and then empties the batch.
    pub fn write_batch(&mut self, batch: &SnapshotBatch, at: UnixMillis) -> Result<(), StoreError> {
        if batch.is_empty() {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        let write_seq = next_write_seq(&transaction)?;
        for change in batch.objects.values() {
            match change {
                SnapshotChange::Upsert(object) => {
                    write_object(&transaction, &object.borrowed(), write_seq)?;
                }
                SnapshotChange::Delete(key) => delete_object(&transaction, key)?,
            }
        }
        for (scope, freshness) in &batch.scopes {
            write_scope(&transaction, scope, StoredScope::from_freshness(freshness))?;
        }
        for entry in &batch.journal {
            insert_journal_entry(&transaction, entry)?;
        }
        record_snapshot_info(&transaction, at, write_seq)?;
        transaction.commit()?;
        Ok(())
    }

    /// Applies object changes in one transaction: a shortcut for a batch without scope
    /// changes or journal entries. The last change of an object wins.
    pub fn apply(&mut self, changes: &[SnapshotChange], at: UnixMillis) -> Result<(), StoreError> {
        let mut batch = SnapshotBatch::new();
        for change in changes {
            batch.push(change.clone());
        }
        self.write_batch(&batch, at)
    }

    /// Replaces the whole snapshot with `state` (after a relist), in one transaction:
    /// its objects, and the freshness of its scopes (see [`SnapshotBatch::set_freshness`]
    /// for what is kept). Undecoded records are not stored; the journal is kept.
    pub fn save_state(&mut self, state: &State, at: UnixMillis) -> Result<(), StoreError> {
        let transaction = self.connection.transaction()?;
        let write_seq = next_write_seq(&transaction)?;
        transaction.execute("DELETE FROM snapshot", [])?;
        transaction.execute("DELETE FROM snapshot_scope", [])?;
        for object in objects_of(state) {
            write_object(&transaction, &object, write_seq)?;
        }
        for (scope, freshness) in &state.freshness {
            write_scope(&transaction, scope, StoredScope::from_freshness(freshness))?;
        }
        record_snapshot_info(&transaction, at, write_seq)?;
        transaction.commit()?;
        Ok(())
    }

    /// Reads the whole snapshot back (first display, restart).
    ///
    /// Freshness rule: nothing read back is live.
    /// - Each tracked scope of the snapshot (the scope of a watch whose list completed,
    ///   with or without objects) gets [`Freshness::Cache`] at the snapshot time if its
    ///   watch was live at the last write, else at its own older time. So a namespace
    ///   whose objects were all deleted shows "cache", not "not tracked". When the watch
    ///   completes a new list, the engine sets the same scope live (a watch that now
    ///   covers more must also replace the narrower scopes).
    /// - A kind with objects that no tracked scope covers gets [`Freshness::Cache`] at the
    ///   snapshot time for its cluster-wide scope `(kind, None)`. A later live scope of
    ///   that kind, per namespace or cluster-wide, overrides it without any clean-up.
    ///
    /// A payload that does not decode gives [`StoreError::InvalidPayload`] with its row
    /// number (1-based, in key order).
    pub fn load_state(&self) -> Result<LoadedSnapshot, StoreError> {
        let taken_at = self.snapshot_time()?;
        let mut state = self.read_objects()?;
        if let Some(at) = taken_at {
            let scopes = self.read_scopes()?;
            for kind in kinds_not_covered(&state, &scopes) {
                let scope = Scope {
                    kind,
                    namespace: None,
                };
                state.set_freshness(scope, Freshness::Cache { at });
            }
            for (scope, stored) in scopes {
                let cached_at = stored.proof_at().unwrap_or(at);
                state.set_freshness(scope, Freshness::Cache { at: cached_at });
            }
        }
        Ok(LoadedSnapshot { state, taken_at })
    }

    /// Number of objects in the snapshot.
    pub fn object_count(&self) -> Result<u64, StoreError> {
        let count: i64 = self
            .connection
            .query_row("SELECT COUNT(*) FROM snapshot", [], |row| row.get(0))?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Reads the journal table back, in `seq` order.
    pub fn read_journal(&self) -> Result<Vec<JournalEntry>, StoreError> {
        let mut statement = self.connection.prepare(
            "SELECT seq, received_at, kind, namespace, name, diff FROM journal ORDER BY seq",
        )?;
        journal_entries(statement.query([])?)
    }

    /// The journal entries of the ExternalSecrets the 24 h history needs, in `seq`
    /// order: every entry received since `since`, and for each ExternalSecret the last
    /// `Ready` change or deletion received before (the state at `since`). Read through
    /// the partial index of the ExternalSecret entries (schema version 3), never by a
    /// scan of the whole journal (the Pods fill it).
    pub fn read_external_secret_journal(
        &self,
        since: UnixMillis,
    ) -> Result<Vec<JournalEntry>, StoreError> {
        // The kind is written as a literal: SQLite only uses a partial index when the
        // query repeats its condition.
        let sql = format!(
            "SELECT seq, received_at, kind, namespace, name, diff FROM journal
             WHERE kind = '{kind}' AND received_at >= ?1
             UNION ALL
             SELECT MAX(seq), received_at, kind, namespace, name, diff FROM journal
             WHERE kind = '{kind}' AND received_at < ?1
               AND (diff LIKE '{{\"change\":\"ready_changed\"%'
                    OR diff LIKE '{{\"change\":\"deleted\"%')
             GROUP BY namespace, name
             ORDER BY 1",
            kind = super::sqlite::EXTERNAL_SECRET_KIND,
        );
        let mut statement = self.connection.prepare(&sql)?;
        journal_entries(statement.query(params![since])?)
    }

    /// Moves the WAL content into the main file and truncates the WAL
    /// (`wal_checkpoint(TRUNCATE)`). The engine calls it from time to time.
    pub fn checkpoint(&self) -> Result<(), StoreError> {
        self.connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_row| Ok(()))?;
        Ok(())
    }

    /// Runs `PRAGMA quick_check` (in the background after the first display).
    /// A damaged file gives [`StoreError::Corrupt`]: call
    /// [`SnapshotStore::rebuild_after_corruption`].
    pub fn quick_check(&self) -> Result<(), StoreError> {
        super::retention::quick_check_on(&self.connection)
    }

    /// The SQLite connection, for the store module's own helpers and tests.
    pub fn connection(&self) -> &rusqlite::Connection {
        &self.connection
    }

    /// The SQLite connection for writing (the overview tables, [`super::overview`]).
    pub(super) fn connection_mut(&mut self) -> &mut rusqlite::Connection {
        &mut self.connection
    }

    /// The snapshot time, `None` when nothing was ever written.
    fn snapshot_time(&self) -> Result<Option<UnixMillis>, StoreError> {
        let taken_at = self
            .connection
            .query_row(
                "SELECT taken_at FROM snapshot_info WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(taken_at)
    }

    /// Reads every object into a new state, in key order.
    fn read_objects(&self) -> Result<State, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT payload FROM snapshot ORDER BY kind, namespace, name")?;
        let mut rows = statement.query([])?;
        let mut state = State::new();
        let mut row_number = 0;
        while let Some(row) = rows.next()? {
            row_number += 1;
            let payload: String = row.get(0)?;
            decode_payload(&payload, row_number)?.insert_into(&mut state);
        }
        Ok(state)
    }

    /// Reads the tracked scopes.
    fn read_scopes(&self) -> Result<BTreeMap<Scope, StoredScope>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT kind, namespace, proof_at FROM snapshot_scope")?;
        let mut rows = statement.query([])?;
        let mut scopes = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let row_number = scopes.len() + 1;
            let kind_name: String = row.get(0)?;
            let namespace: String = row.get(1)?;
            let proof_at: Option<UnixMillis> = row.get(2)?;
            let scope = Scope {
                kind: kind_column(&kind_name, row_number)?,
                namespace: namespace_from_column(namespace),
            };
            let stored = match proof_at {
                Some(at) => StoredScope::CurrentAsOf(at),
                None => StoredScope::LiveAtLastWrite,
            };
            scopes.insert(scope, stored);
        }
        Ok(scopes)
    }
}

/// The `namespace` column of a key: `''` for a cluster-scoped object.
fn namespace_column(key: &ObjectKey) -> &str {
    key.namespace.as_deref().unwrap_or("")
}

/// The `namespace` column of a scope: `''` for a cluster-wide watch.
fn scope_namespace_column(scope: &Scope) -> &str {
    scope.namespace.as_deref().unwrap_or("")
}

/// The namespace stored in a `namespace` column: `''` means none.
fn namespace_from_column(namespace: String) -> Option<String> {
    (!namespace.is_empty()).then_some(namespace)
}

/// The kind stored in a `kind` column.
fn kind_column(kind_name: &str, row_number: usize) -> Result<Kind, StoreError> {
    kind_from_name(kind_name).ok_or_else(|| StoreError::invalid_payload(row_number, "kind"))
}

/// The number of the next write batch (one per transaction).
fn next_write_seq(transaction: &Transaction<'_>) -> Result<i64, StoreError> {
    let last: Option<i64> = transaction
        .query_row(
            "SELECT last_seq FROM snapshot_info WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(last.unwrap_or(0) + 1)
}

/// Records the snapshot time and the write batch number.
fn record_snapshot_info(
    transaction: &Transaction<'_>,
    at: UnixMillis,
    write_seq: i64,
) -> Result<(), StoreError> {
    transaction.execute(
        "INSERT OR REPLACE INTO snapshot_info (id, taken_at, last_seq) VALUES (1, ?1, ?2)",
        params![at, write_seq],
    )?;
    Ok(())
}

/// Inserts or replaces the row of one object.
fn write_object(
    transaction: &Transaction<'_>,
    object: &BorrowedObject<'_>,
    write_seq: i64,
) -> Result<(), StoreError> {
    let key = object.key();
    let payload = to_payload(object)?;
    let mut statement = transaction.prepare_cached(
        "INSERT OR REPLACE INTO snapshot (kind, namespace, name, uid, payload, updated_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    statement.execute(params![
        key.kind.as_str(),
        namespace_column(&key),
        key.name,
        &object.meta().uid.0[..],
        payload,
        write_seq,
    ])?;
    Ok(())
}

/// Deletes the row of one object (nothing happens if there is none).
fn delete_object(transaction: &Transaction<'_>, key: &ObjectKey) -> Result<(), StoreError> {
    let mut statement = transaction
        .prepare_cached("DELETE FROM snapshot WHERE kind = ?1 AND namespace = ?2 AND name = ?3")?;
    statement.execute(params![key.kind.as_str(), namespace_column(key), key.name])?;
    Ok(())
}

/// Inserts, replaces or deletes the row of one scope.
fn write_scope(
    transaction: &Transaction<'_>,
    scope: &Scope,
    stored: StoredScope,
) -> Result<(), StoreError> {
    let kind = scope.kind.as_str();
    let namespace = scope_namespace_column(scope);
    if stored == StoredScope::NotTracked {
        let mut statement = transaction
            .prepare_cached("DELETE FROM snapshot_scope WHERE kind = ?1 AND namespace = ?2")?;
        statement.execute(params![kind, namespace])?;
    } else {
        let mut statement = transaction.prepare_cached(
            "INSERT OR REPLACE INTO snapshot_scope (kind, namespace, proof_at)
             VALUES (?1, ?2, ?3)",
        )?;
        statement.execute(params![kind, namespace, stored.proof_at()])?;
    }
    Ok(())
}

/// Appends one journal entry. SQLite gives it the next `seq` (plain `INSERT`: an entry
/// is never replaced).
fn insert_journal_entry(
    transaction: &Transaction<'_>,
    entry: &PendingJournalEntry,
) -> Result<(), StoreError> {
    let diff = to_payload(&entry.change)?;
    let mut statement = transaction.prepare_cached(
        "INSERT INTO journal (received_at, kind, namespace, name, diff)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    statement.execute(params![
        entry.received_at,
        entry.key.kind.as_str(),
        namespace_column(&entry.key),
        entry.key.name,
        diff,
    ])?;
    Ok(())
}

/// Decodes journal rows (`seq, received_at, kind, namespace, name, diff`).
fn journal_entries(mut rows: rusqlite::Rows<'_>) -> Result<Vec<JournalEntry>, StoreError> {
    let mut entries = Vec::new();
    while let Some(row) = rows.next()? {
        let row_number = entries.len() + 1;
        let seq: i64 = row.get(0)?;
        let kind_name: String = row.get(2)?;
        let namespace: String = row.get(3)?;
        let diff: String = row.get(5)?;
        let change = from_json::<TrackedChange>(&diff)
            .map_err(|error| StoreError::invalid_payload(row_number, &error.json_path))?;
        entries.push(JournalEntry {
            seq: u64::try_from(seq).map_err(|_| StoreError::invalid_payload(row_number, "seq"))?,
            at_ms: row.get(1)?,
            key: ObjectKey {
                kind: kind_column(&kind_name, row_number)?,
                namespace: namespace_from_column(namespace),
                name: row.get(4)?,
            },
            change,
        });
    }
    Ok(entries)
}

/// Serializes a model value for a payload column.
fn to_payload<T: Serialize>(value: &T) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::invalid_payload(0, "."))
}

/// Decodes one payload, reporting the row number and the JSON path on failure.
fn decode_payload(payload: &str, row_number: usize) -> Result<StoredObject, StoreError> {
    from_json::<StoredObject>(payload)
        .map_err(|error| StoreError::invalid_payload(row_number, &error.json_path))
}

/// The kinds that have at least one object outside every tracked scope.
fn kinds_not_covered(state: &State, scopes: &BTreeMap<Scope, StoredScope>) -> BTreeSet<Kind> {
    let is_covered = |key: &ObjectKey| {
        let namespace_scope = Scope {
            kind: key.kind,
            namespace: key.namespace.clone(),
        };
        let cluster_scope = Scope {
            kind: key.kind,
            namespace: None,
        };
        scopes.contains_key(&namespace_scope) || scopes.contains_key(&cluster_scope)
    };
    let keys = state
        .pods
        .keys()
        .chain(state.external_secrets.keys())
        .chain(state.secret_stores.keys())
        .chain(state.secrets.keys())
        .chain(state.config_maps.keys())
        .chain(state.events.keys());
    keys.filter(|key| !is_covered(key))
        .map(|key| key.kind)
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::model::{Sym, Uid};

    use super::*;

    fn pod(namespace: &str, name: &str) -> Pod {
        Pod {
            meta: Meta {
                name: Sym::new(name),
                namespace: Some(Sym::new(namespace)),
                uid: Uid([7; 16]),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn borrowed_form_reads_back_as_a_stored_object() {
        let object = StoredObject::from(pod("payments", "api-0"));
        let json = to_payload(&object.borrowed()).unwrap();
        assert!(json.starts_with(r#"{"kind":"pod","object":{"#), "{json}");
        assert_eq!(decode_payload(&json, 1).unwrap(), object);
    }

    #[test]
    fn a_bad_payload_reports_its_row_and_path() {
        let error = decode_payload(r#"{"kind":"pod","object":{"meta":{"name":3}}}"#, 4);
        assert!(
            matches!(&error, Err(StoreError::InvalidPayload { line: 4, json_path }) if json_path.contains("name")),
            "{error:?}"
        );
    }

    #[test]
    fn batch_keeps_the_last_change_of_each_object() {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let mut batch = SnapshotBatch::new();
        batch.push(SnapshotChange::Upsert(pod("payments", "api-0").into()));
        batch.push(SnapshotChange::Upsert(pod("payments", "api-1").into()));
        batch.push(SnapshotChange::Delete(ObjectKey::namespaced(
            Kind::Pod,
            "payments",
            "api-0",
        )));
        assert_eq!(batch.len(), 2);
        assert_eq!(batch.flush(&mut store, 10).unwrap(), 2);
        assert!(batch.is_empty());
        let loaded = store.load_state().unwrap();
        let names: Vec<&str> = loaded
            .state
            .pods
            .keys()
            .map(|key| key.name.as_str())
            .collect();
        assert_eq!(names, vec!["api-1"]);
        assert_eq!(loaded.taken_at, Some(10));
    }

    #[test]
    fn an_empty_batch_writes_nothing() {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        store.apply(&[], 10).unwrap();
        assert_eq!(store.load_state().unwrap().taken_at, None);
    }

    #[test]
    fn cluster_scoped_objects_use_an_empty_namespace_column() {
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let cluster_store = SecretStore {
            meta: Meta {
                name: Sym::new("vault"),
                ..Default::default()
            },
            scope: crate::model::StoreScope::Cluster,
            ..Default::default()
        };
        store
            .apply(&[SnapshotChange::Upsert(cluster_store.into())], 5)
            .unwrap();
        store
            .apply(
                &[SnapshotChange::Upsert(pod("payments", "api-0").into())],
                6,
            )
            .unwrap();
        let namespace: String = store
            .connection()
            .query_row(
                "SELECT namespace FROM snapshot WHERE kind = 'ClusterSecretStore'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(namespace, "");
        let loaded = store.load_state().unwrap();
        let key = ObjectKey::cluster(Kind::ClusterSecretStore, "vault");
        assert!(loaded.state.secret_stores.contains_key(&key));
        assert_eq!(
            loaded.state.freshness_for(Kind::ClusterSecretStore, None),
            Freshness::Cache { at: 6 }
        );
    }

    #[test]
    fn the_external_secret_journal_holds_the_day_and_the_state_before_it() {
        use crate::model::ConditionStatus;

        let es = |name: &str| ObjectKey::namespaced(Kind::ExternalSecret, "payments", name);
        let pod_key = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let ready = |status, since| TrackedChange::ReadyChanged { status, since };
        let mut store = SnapshotStore::open_in_memory().unwrap();
        let mut batch = SnapshotBatch::new();
        // Before the day: two Ready changes of db (the last one counts), an old refresh
        // (left out), a deletion of gone, and a Pod.
        batch.push_journal(es("db"), 100, ready(ConditionStatus::True, 90));
        batch.push_journal(es("db"), 200, ready(ConditionStatus::False, 190));
        batch.push_journal(
            es("db"),
            300,
            TrackedChange::Refreshed { refresh_time: 290 },
        );
        batch.push_journal(es("gone"), 350, ready(ConditionStatus::False, 340));
        batch.push_journal(es("gone"), 400, TrackedChange::Deleted);
        batch.push_journal(pod_key.clone(), 450, TrackedChange::Deleted);
        // In the day.
        batch.push_journal(
            es("db"),
            1_000,
            TrackedChange::Refreshed { refresh_time: 990 },
        );
        batch.push_journal(pod_key, 1_100, TrackedChange::Deleted);
        store.write_batch(&batch, 1_200).unwrap();

        let entries = store.read_external_secret_journal(1_000).unwrap();
        let read: Vec<(String, UnixMillis, TrackedChange)> = entries
            .iter()
            .map(|entry| (entry.key.name.clone(), entry.at_ms, entry.change.clone()))
            .collect();
        assert_eq!(
            read,
            vec![
                ("db".to_string(), 200, ready(ConditionStatus::False, 190)),
                ("gone".to_string(), 400, TrackedChange::Deleted),
                (
                    "db".to_string(),
                    1_000,
                    TrackedChange::Refreshed { refresh_time: 990 }
                ),
            ]
        );
        assert!(entries.windows(2).all(|pair| pair[0].seq < pair[1].seq));

        // The query goes through the partial index, never a scan of the journal.
        let plan: Vec<String> = {
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT seq FROM journal
                 WHERE kind = '{}' AND received_at >= 1000",
                super::super::sqlite::EXTERNAL_SECRET_KIND
            );
            let mut statement = store.connection().prepare(&sql).unwrap();
            statement
                .query_map([], |row| row.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert!(
            plan.iter()
                .any(|step| step.contains("journal_external_secrets")),
            "{plan:?}"
        );
        assert_eq!(
            super::super::sqlite::EXTERNAL_SECRET_KIND,
            Kind::ExternalSecret.as_str()
        );
    }
}
