//! Writing the snapshot and the journal in 100 ms batches.
//!
//! Every change of the state is pushed into a [`SnapshotBatch`] at once, and the batch is
//! written in one transaction at most every [`FLUSH_INTERVAL_MS`]. Without a store
//! (memory-only mode), nothing is kept.

use kd_api::time::{DurationMillis, is_due};
use kd_api::{Freshness, ObjectKey, Scope, UnixMillis};

use crate::store::{
    LoadedSnapshot, SnapshotBatch, SnapshotChange, SnapshotStore, StoreError, StoredObject,
    TrackedChange,
};

/// Shortest time between two writes of the snapshot.
pub const FLUSH_INTERVAL_MS: DurationMillis = 100;

/// The store of the partition, if any, and the changes waiting to be written.
#[derive(Debug)]
pub(crate) struct Persistence {
    store: Option<SnapshotStore>,
    batch: SnapshotBatch,
    last_flush_at: Option<UnixMillis>,
}

impl Persistence {
    /// Persistence into `store`, or memory only with `None`.
    pub(crate) fn new(store: Option<SnapshotStore>) -> Self {
        Persistence {
            store,
            batch: SnapshotBatch::new(),
            last_flush_at: None,
        }
    }

    /// Whether a store is open (on disk or in memory).
    pub(crate) fn has_store(&self) -> bool {
        self.store.is_some()
    }

    /// The store, if one is open.
    pub(crate) fn store(&self) -> Option<&SnapshotStore> {
        self.store.as_ref()
    }

    /// The store, if one is open, to write the overview history.
    pub(crate) fn store_mut(&mut self) -> Option<&mut SnapshotStore> {
        self.store.as_mut()
    }

    /// Number of changes waiting to be written.
    pub(crate) fn pending(&self) -> usize {
        self.batch.len()
    }

    /// Records a new or updated object.
    pub(crate) fn upsert(&mut self, object: impl Into<StoredObject>) {
        if self.has_store() {
            self.batch.push(SnapshotChange::Upsert(object.into()));
        }
    }

    /// Records a deleted object.
    pub(crate) fn delete(&mut self, key: &ObjectKey) {
        if self.has_store() {
            self.batch.push(SnapshotChange::Delete(key.clone()));
        }
    }

    /// Records the new freshness of a scope.
    pub(crate) fn set_freshness(&mut self, scope: &Scope, freshness: &Freshness) {
        if self.has_store() {
            self.batch.set_freshness(scope.clone(), freshness.clone());
        }
    }

    /// Records a tracked change of `key` received at `at`.
    pub(crate) fn journal(&mut self, key: &ObjectKey, at: UnixMillis, change: TrackedChange) {
        if self.has_store() {
            self.batch.push_journal(key.clone(), at, change);
        }
    }

    /// Reads the snapshot back (`None` without a store).
    pub(crate) fn load(&self) -> Option<Result<LoadedSnapshot, StoreError>> {
        self.store.as_ref().map(SnapshotStore::load_state)
    }

    /// Takes the store out (to rebuild it after a corruption).
    pub(crate) fn take_store(&mut self) -> Option<SnapshotStore> {
        self.batch = SnapshotBatch::new();
        self.store.take()
    }

    /// Puts a store in (after a rebuild).
    pub(crate) fn set_store(&mut self, store: SnapshotStore) {
        self.store = Some(store);
    }

    /// Writes the pending changes when [`FLUSH_INTERVAL_MS`] elapsed since the last write
    /// (`force` ignores the interval). On failure the store is dropped: the app goes on
    /// in memory only, and the error is returned for the notice. A damaged store stays: the
    /// engine takes it out to rebuild it.
    pub(crate) fn flush_due(&mut self, now: UnixMillis, force: bool) -> Result<(), StoreError> {
        let interval_elapsed = is_due(self.last_flush_at, now, FLUSH_INTERVAL_MS);
        if self.batch.is_empty() || !(force || interval_elapsed) {
            return Ok(());
        }
        let Some(store) = self.store.as_mut() else {
            self.batch = SnapshotBatch::new();
            return Ok(());
        };
        self.last_flush_at = Some(now);
        match self.batch.flush(store, now) {
            Ok(_) => Ok(()),
            Err(StoreError::Corrupt) => Err(StoreError::Corrupt),
            Err(error) => {
                self.store = None;
                self.batch = SnapshotBatch::new();
                Err(error)
            }
        }
    }
}
