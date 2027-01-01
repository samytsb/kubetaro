//! Applying one delta: decoding its object, then updating the state and everything that
//! derives from it (reverse index, tables, store batch, chain dependencies, freshness).

use std::collections::BTreeSet;

use kd_api::codes::param;
use kd_api::{Code, Freshness, Kind, ObjectKey, Params, Scope, UnixMillis};

use super::decode::{Decoded, decode_object, event_with_key, identity_key, is_metadata_refusal};
use super::relist::{covers, covers_key};
use super::{ApplyOutcome, Engine, WarningList, scope_of};
use crate::changes::Readiness;
use crate::model::event::EventType;
use crate::model::{
    DecodeError, Delta, DeltaOp, EventCompact, ExternalSecret, FirstList, Meta, SecretStore, Uid,
    Undecoded,
};
use crate::overview::HOLE_MS;
use crate::store::TrackedChange;
use crate::table::{external_secret_row, pod_row};

impl Engine {
    /// Applies one delta at `now`: decodes its object, updates the state, the tables, the
    /// reverse index, the store batch and the freshness of its scope, and marks the chain
    /// dirty when one of its dependencies changed.
    ///
    /// - `init_started` starts buffering the list of the scope; `init_applied` objects
    ///   are buffered; `init_done` replaces the objects of the scope with the buffered
    ///   ones and makes the scope live;
    /// - `applied` and `deleted` change one object; every delta is a proof of life, and
    ///   makes a "possibly stale" scope live again once its list completed;
    /// - `watch_error` makes the scope "possibly stale", or "forbidden" for
    ///   `rbac.forbidden`, and sends a notice;
    /// - an object that does not decode is counted as undecoded in its scope and its
    ///   previous version is removed, so it is never shown with old data. A Secret or a
    ///   ConfigMap that does not come in the metadata-only form stops its watch for good
    ///   (`watch.metadata_unsupported`).
    pub fn apply_delta(&mut self, delta: &Delta, now: UnixMillis) -> ApplyOutcome {
        let scope = delta.scope();
        // The kinds of the generic browser are never engine state.
        if matches!(delta.kind, Kind::Owner | Kind::Resource(_)) || self.watches.is_stopped(&scope)
        {
            return ApplyOutcome::Ignored;
        }
        match delta.op {
            DeltaOp::InitStarted => {
                self.watches.note_proof(&scope, now);
                self.relists.start(&scope);
                ApplyOutcome::Buffered
            }
            DeltaOp::InitApplied => {
                self.watches.note_proof(&scope, now);
                self.apply_listed_object(delta, &scope, now)
            }
            DeltaOp::InitDone => {
                self.finish_list(&scope, now);
                ApplyOutcome::FreshnessChanged
            }
            DeltaOp::Applied => {
                self.note_proof_of_life(&scope, now);
                self.apply_object(delta, &scope, now)
            }
            DeltaOp::Deleted => {
                self.note_proof_of_life(&scope, now);
                self.delete_object(delta, &scope, now)
            }
            DeltaOp::Heartbeat => {
                if self.note_proof_of_life(&scope, now) {
                    ApplyOutcome::FreshnessChanged
                } else {
                    ApplyOutcome::Ignored
                }
            }
            DeltaOp::WatchError => {
                let code = delta.error.unwrap_or(Code::WatchError);
                self.fail_watch(&scope, code, now);
                ApplyOutcome::FreshnessChanged
            }
        }
    }

    /// The host stopped the per-namespace watch of `scope` because its namespace left
    /// the plan (namespaces of interest, fallback plan): nothing of the scope is shown or
    /// counted as current any more. Its objects, undecoded records and freshness go (the
    /// store drops them too), its list in progress is dropped, and its proof of life is
    /// forgotten, so it never turns "possibly stale" and never holds back the overview
    /// counters. The issues its Pods told go without being "resolved today": nobody solved
    /// them.
    ///
    /// A cluster-wide scope stops when the cluster does not have the kind: nobody waits for it
    /// nor says that it could not be read, and what an earlier session kept of it stays, dated.
    ///
    /// The ExternalSecrets and SecretStores of a namespace are left as they are: its
    /// ExternalSecrets are what brings it back into the plan (a namespace pushed out by the
    /// cap), so they stay, "possibly stale" once silent.
    ///
    /// A namespace that a cluster-wide watch of the same kind covers again (it listed
    /// and was not refused since: the kind left its per-namespace fallback) keeps its
    /// objects, which that list holds; only the namespace watch and its freshness go.
    /// `refused_cluster_wide` (a refusal the engine cannot see) rules that out: for
    /// Events, the ESO Event list makes the cluster-wide scope live while the Warning
    /// Event watch may still be refused.
    pub fn unwatch(&mut self, scope: &Scope, refused_cluster_wide: bool, now: UnixMillis) {
        if matches!(scope.kind, Kind::Owner | Kind::Resource(_)) {
            return;
        }
        if self.state.awaited.remove(scope).is_some() {
            self.note_scope_change(scope);
        }
        let Some(namespace) = scope.namespace.as_deref() else {
            self.relists.abandon(scope);
            let last_proof = self.last_proof_of(scope, now);
            self.watches.forget(scope);
            match self.state.freshness.get(scope) {
                Some(Freshness::Live) => {
                    self.set_scope_freshness(scope, Freshness::PossiblyStale { last_proof });
                }
                Some(Freshness::Forbidden { .. } | Freshness::Untracked) => {
                    self.state.freshness.remove(scope);
                    self.persistence.set_freshness(scope, &Freshness::Untracked);
                    self.note_scope_change(scope);
                }
                _ => {}
            }
            return;
        };
        if !refused_cluster_wide && self.covered_cluster_wide(scope.kind) {
            self.relists.abandon(scope);
            self.watches.forget(scope);
            if scope.kind == Kind::Event {
                // The Warning Events of the other namespaces come back with the
                // cluster-wide watch: their occurrences of the gap are not counted.
                self.overview.sampler.restart_event_counting(now);
            }
            if self.state.freshness.remove(scope).is_some() {
                self.persistence.set_freshness(scope, &Freshness::Untracked);
                self.note_scope_change(scope);
            }
            return;
        }
        if matches!(scope.kind, Kind::ExternalSecret | Kind::SecretStore) {
            return;
        }
        self.relists.abandon(scope);
        self.watches.forget(scope);
        for key in self.keys_covered_by(scope) {
            let event = self.state.events.get(&key).cloned();
            self.remove_object(&key, event, scope, now);
        }
        if scope.kind == Kind::Pod {
            self.issues.tracker.forget_pods_of(namespace);
        }
        if scope.kind == Kind::Event {
            // Its Events may come back with a later watch: their occurrences of the gap
            // are not counted then.
            self.overview.sampler.restart_event_counting(now);
        }
        self.clear_undecoded_covered_by(scope);
        self.interner.purge_unused();
        if self.state.freshness.remove(scope).is_some() {
            self.persistence.set_freshness(scope, &Freshness::Untracked);
            self.note_scope_change(scope);
        }
    }

    /// Whether a running cluster-wide watch of `kind` covers every namespace: it
    /// listed in this engine and its scope is live or "possibly stale" (not refused).
    pub(super) fn covered_cluster_wide(&self, kind: Kind) -> bool {
        let cluster_wide = Scope {
            kind,
            namespace: None,
        };
        self.watches.is_listed(&cluster_wide)
            && matches!(
                self.state.freshness.get(&cluster_wide),
                Some(Freshness::Live | Freshness::PossiblyStale { .. })
            )
    }

    /// Records a proof of life of a watch; a listed scope that was "possibly stale" is
    /// live again. Returns whether the freshness changed.
    fn note_proof_of_life(&mut self, scope: &Scope, now: UnixMillis) -> bool {
        self.watches.note_proof(scope, now);
        let stale = matches!(
            self.state.freshness.get(scope),
            Some(Freshness::PossiblyStale { .. })
        );
        if stale && self.watches.is_listed(scope) {
            self.note_source_back(scope, now);
            self.set_scope_freshness(scope, Freshness::Live);
            return true;
        }
        false
    }

    /// An object of an initial list: buffered while the list is in progress, applied at
    /// once otherwise (a list that did not announce its start).
    fn apply_listed_object(
        &mut self,
        delta: &Delta,
        scope: &Scope,
        now: UnixMillis,
    ) -> ApplyOutcome {
        let Some(json) = delta.object_json() else {
            return ApplyOutcome::Ignored;
        };
        if self.relists.buffer_mut(scope).is_none() {
            return self.apply_object(delta, scope, now);
        }
        match decode_object(delta.kind, json, &mut self.interner) {
            Ok(object) => {
                self.note_secret_change(&object, json, scope, now);
                if let Some(buffer) = self.relists.buffer_mut(scope) {
                    buffer.objects.push(object);
                }
                ApplyOutcome::Buffered
            }
            Err(error) if is_metadata_refusal(delta.kind, &error) => {
                self.stop_metadata_watch(scope, now);
                ApplyOutcome::Ignored
            }
            Err(error) => {
                let record = Undecoded::from_failure(delta.kind, json, &error, &mut self.interner);
                if let Some(buffer) = self.relists.buffer_mut(scope) {
                    buffer.undecoded.push(record);
                }
                ApplyOutcome::Undecoded
            }
        }
    }

    /// An added or modified object.
    fn apply_object(&mut self, delta: &Delta, scope: &Scope, now: UnixMillis) -> ApplyOutcome {
        let Some(json) = delta.object_json() else {
            return ApplyOutcome::Ignored;
        };
        match decode_object(delta.kind, json, &mut self.interner) {
            Ok(object) => {
                self.note_secret_change(&object, json, scope, now);
                self.upsert_object(object, scope, now);
                ApplyOutcome::Upserted
            }
            Err(error) => self.record_decode_failure(delta.kind, json, &error, scope, now),
        }
    }

    /// A deleted object. Its key comes from the decoded object, or from its identity
    /// alone when it does not decode.
    fn delete_object(&mut self, delta: &Delta, scope: &Scope, now: UnixMillis) -> ApplyOutcome {
        let Some(json) = delta.object_json() else {
            return ApplyOutcome::Ignored;
        };
        let (key, event) = match decode_object(delta.kind, json, &mut self.interner) {
            Ok(object) => {
                let key = object.key();
                let event = match object {
                    Decoded::Event(event) => Some(event),
                    _ => None,
                };
                (key, event)
            }
            Err(_) => {
                let Some(key) = identity_key(delta.kind, json) else {
                    return ApplyOutcome::Ignored;
                };
                (key, None)
            }
        };
        self.forget_undecoded(&key);
        if key.kind == Kind::Event {
            // Only a real deletion forgets the baseline of a Warning Event: the other
            // Event watch's relist also removes it from the state (see finish_list). A
            // late deletion of an older uid keeps the baseline of the recreated Event.
            let uid = event.as_ref().map_or(Uid::NIL, |event| event.meta.uid);
            self.overview.sampler.forget_event(&key, uid);
        }
        if self.remove_object(&key, event, scope, now) {
            self.note_deletion(&key, scope, now);
            ApplyOutcome::Removed
        } else {
            ApplyOutcome::Ignored
        }
    }

    /// Completes the list of `scope`: the buffered objects replace the objects of the
    /// scope in one step, its undecoded records are replaced, and the scope becomes live.
    fn finish_list(&mut self, scope: &Scope, now: UnixMillis) {
        self.watches.note_listed(scope, now);
        // A refused scope that lists again comes back after a gap too (a server that
        // refused for a moment as it restarted).
        if matches!(
            self.state.freshness.get(scope),
            Some(Freshness::PossiblyStale { .. } | Freshness::Forbidden { .. })
        ) {
            self.note_source_back(scope, now);
        }
        if let Some(buffer) = self.relists.finish(scope) {
            let listed: BTreeSet<ObjectKey> = buffer.objects.iter().map(Decoded::key).collect();
            // Listed too, though it is not shown: it was not deleted.
            let undecoded: BTreeSet<ObjectKey> =
                buffer.undecoded.iter().filter_map(undecoded_key).collect();
            for key in self.keys_covered_by(scope) {
                if !listed.contains(&key) && self.lists(scope, &key) {
                    let event = self.state.events.get(&key).cloned();
                    self.remove_object(&key, event, scope, now);
                    if !undecoded.contains(&key) {
                        self.note_deletion(&key, scope, now);
                    }
                }
            }
            self.clear_undecoded_covered_by(scope);
            for object in buffer.objects {
                self.upsert_object(object, scope, now);
            }
            for record in buffer.undecoded {
                self.add_undecoded(record);
            }
            // Symbols of objects that disappeared with the relist.
            self.interner.purge_unused();
            if scope.kind == Kind::Pod {
                self.recount_usage();
            }
        }
        if scope.namespace.is_none() {
            // A cluster-wide list covers every namespace: narrower scopes left by the
            // snapshot must not hide it (State::freshness_for reads them first).
            for removed in self.state.remove_freshness_of_kind(scope.kind) {
                if removed != *scope {
                    self.persistence
                        .set_freshness(&removed, &Freshness::Untracked);
                    self.note_scope_change(&removed);
                }
            }
        }
        // The Events of the whole cluster have a second list (`note_warnings`).
        let has_second = scope.kind == Kind::Event && scope.namespace.is_none();
        self.state.awaited.retain(|awaited, _| {
            has_second && awaited == scope
                || !covers(scope, awaited.kind, awaited.namespace.as_deref())
        });
        self.set_scope_freshness(scope, Freshness::Live);
    }

    /// Whether the list of `scope` holds the object `key`, which it covers, as long as that one
    /// exists. The Events have several lists: the first one of the whole cluster holds those of
    /// the ExternalSecrets, the others the Warning Events.
    fn lists(&self, scope: &Scope, key: &ObjectKey) -> bool {
        let Some(event) = self.state.events.get(key) else {
            return true;
        };
        if scope.namespace.is_none() {
            return is_of_external_secrets(event);
        }
        let cluster_wide = Scope {
            kind: Kind::Event,
            namespace: None,
        };
        event.event_type == EventType::Warning || !self.watches.is_listed(&cluster_wide)
    }

    /// The second list of the Events of the whole cluster, the Warning Events, starts, was read
    /// or was refused. What it holds comes one by one ([`DeltaOp::Applied`]): those that were
    /// there before stay until it was read, and go with it when it does not hold them. Refused,
    /// it says nothing of them any more; a namespace whose Events are read by themselves keeps
    /// its own.
    pub fn note_warnings(&mut self, list: WarningList, now: UnixMillis) {
        let events = Scope {
            kind: Kind::Event,
            namespace: None,
        };
        let held = |engine: &Engine| -> BTreeSet<ObjectKey> {
            let held = engine.state.events.iter();
            held.filter(|(_, event)| !is_of_external_secrets(event))
                .map(|(key, _)| key.clone())
                .collect()
        };
        let gone = match list {
            WarningList::Started => {
                self.unlisted_warnings = held(self);
                return;
            }
            WarningList::Read => {
                if self.state.awaited.remove(&events).is_some() {
                    self.note_scope_change(&events);
                }
                std::mem::take(&mut self.unlisted_warnings)
            }
            WarningList::Refused => {
                self.unlisted_warnings.clear();
                let mut held = held(self);
                held.retain(|key| {
                    !self.watches.is_listed(&Scope {
                        kind: Kind::Event,
                        namespace: key.namespace.clone(),
                    })
                });
                held
            }
        };
        for key in gone {
            let event = self.state.events.get(&key).cloned();
            self.remove_object(&key, event, &events, now);
        }
        self.interner.purge_unused();
    }

    /// A Pod, Event or ExternalSecret scope comes back after a gap ("possibly stale" or
    /// refused before its list, "possibly stale" before its next proof of life): the restarts,
    /// the Warning Event occurrences and the syncs of the gap are not counted in the minute it
    /// comes back, and that minute has no count of its own. A watch that ended and that is read
    /// again at once leaves no gap: they are counted with its list.
    fn note_source_back(&mut self, scope: &Scope, now: UnixMillis) {
        let lost_at = self.watches.take_lost(scope);
        if let Some(Freshness::PossiblyStale { last_proof }) = self.state.freshness.get(scope) {
            if now - lost_at.unwrap_or(*last_proof) < HOLE_MS {
                return;
            }
            if matches!(scope.kind, Kind::Pod | Kind::Event) {
                self.overview.sampler.note_hole();
            }
        }
        match scope.kind {
            Kind::Pod if scope.namespace.is_none() => {
                self.overview.sampler.pods_mut().drop_baselines();
            }
            Kind::Pod => {
                for key in self.keys_covered_by(scope) {
                    self.overview.sampler.pods_mut().drop_baseline(&key);
                }
            }
            Kind::Event => self.overview.sampler.restart_event_counting(now),
            Kind::ExternalSecret => self.overview.sampler.restart_sync_counting(now),
            _ => {}
        }
    }

    /// A watch failed: its scope becomes "possibly stale" (or "forbidden"), its list in
    /// progress is dropped, and a notice names the kind and the namespace. A scope that was
    /// never read has nothing old: it stays untracked, or refused, and the state says that its
    /// first list failed ([`FirstList::Failed`]). A watch that is too old (410) sends no notice
    /// and is no such failure: the server ends them in the normal course of things, and the
    /// list is asked again at once.
    fn fail_watch(&mut self, scope: &Scope, code: Code, now: UnixMillis) {
        self.relists.abandon(scope);
        let freshness = if code == Code::RbacForbidden {
            self.state.awaited.remove(scope);
            self.watches.take_lost(scope);
            Freshness::Forbidden { at: now }
        } else {
            let before = self.state.freshness.get(scope).cloned();
            let before = before.unwrap_or(Freshness::Untracked);
            if before.is_live() {
                self.watches.note_lost(scope, now);
            }
            if code != Code::WatchRelist
                && let Some(first) = self.state.awaited.get_mut(scope)
                && *first != FirstList::Failed
            {
                *first = FirstList::Failed;
                self.note_scope_change(scope);
            }
            let is_read = before.is_live() || before.dated_at().is_some();
            if is_read || self.watches.is_listed(scope) {
                Freshness::PossiblyStale {
                    last_proof: self.last_proof_of(scope, now),
                }
            } else {
                before
            }
        };
        self.set_scope_freshness(scope, freshness);
        if code != Code::WatchRelist {
            self.send_notice(code, scope_params(scope));
        }
    }

    /// Stops a Secret or ConfigMap watch whose server did not answer in the
    /// metadata-only form; the core never asks for the full objects.
    fn stop_metadata_watch(&mut self, scope: &Scope, now: UnixMillis) {
        self.relists.abandon(scope);
        let last_proof = self.last_proof_of(scope, now);
        self.watches.stop(scope, now);
        self.set_scope_freshness(scope, Freshness::PossiblyStale { last_proof });
        self.send_notice(Code::WatchMetadataUnsupported, scope_params(scope));
    }

    /// The last proof of life of a scope: from its watch, else the time of its cached
    /// data, else `now`.
    fn last_proof_of(&self, scope: &Scope, now: UnixMillis) -> UnixMillis {
        self.watches
            .last_proof(scope)
            .or_else(|| {
                self.state
                    .freshness
                    .get(scope)
                    .and_then(Freshness::dated_at)
            })
            .unwrap_or(now)
    }

    /// Records an object that did not decode.
    fn record_decode_failure(
        &mut self,
        kind: Kind,
        json: &str,
        error: &DecodeError,
        scope: &Scope,
        now: UnixMillis,
    ) -> ApplyOutcome {
        if is_metadata_refusal(kind, error) {
            self.stop_metadata_watch(scope, now);
            return ApplyOutcome::Ignored;
        }
        let record = Undecoded::from_failure(kind, json, error, &mut self.interner);
        if let Some(key) = undecoded_key(&record) {
            // The previous version would be shown as current: it is dropped.
            let event = self.state.events.get(&key).cloned();
            self.remove_object(&key, event, scope, now);
        }
        self.add_undecoded(record);
        ApplyOutcome::Undecoded
    }

    /// Adds an undecoded record, replacing a previous record of the same object.
    fn add_undecoded(&mut self, record: Undecoded) {
        if let Some(key) = undecoded_key(&record) {
            self.forget_undecoded(&key);
        }
        let scope = record.scope();
        self.state.record_undecoded(record);
        self.note_scope_change(&scope);
    }

    /// Forgets the undecoded record of an object (it decoded, or was deleted).
    fn forget_undecoded(&mut self, key: &ObjectKey) {
        let scope = scope_of(key);
        let Some(records) = self.state.undecoded.get_mut(&scope) else {
            return;
        };
        let before = records.len();
        records.retain(|record| record.name.as_deref() != Some(key.name.as_str()));
        let removed = records.len() != before;
        if records.is_empty() {
            self.state.undecoded.remove(&scope);
        }
        if removed {
            self.note_scope_change(&scope);
        }
    }

    /// Forgets the undecoded records covered by a watch scope (before its list replaces
    /// them).
    fn clear_undecoded_covered_by(&mut self, watch: &Scope) {
        let covered: Vec<Scope> = self
            .state
            .undecoded
            .keys()
            .filter(|scope| covers(watch, scope.kind, scope.namespace.as_deref()))
            .cloned()
            .collect();
        for scope in covered {
            self.state.clear_undecoded(&scope);
            self.note_scope_change(&scope);
        }
    }

    /// The keys of the objects of the state covered by a watch scope.
    fn keys_covered_by(&self, watch: &Scope) -> Vec<ObjectKey> {
        let state = &self.state;
        let keys: Box<dyn Iterator<Item = &ObjectKey>> = match watch.kind {
            Kind::Pod => Box::new(state.pods.keys()),
            Kind::ExternalSecret => Box::new(state.external_secrets.keys()),
            Kind::SecretStore | Kind::ClusterSecretStore => Box::new(state.secret_stores.keys()),
            Kind::Secret => Box::new(state.secrets.keys()),
            Kind::ConfigMap => Box::new(state.config_maps.keys()),
            Kind::Event => Box::new(state.events.keys()),
            Kind::Owner | Kind::Resource(_) => Box::new(std::iter::empty()),
        };
        keys.filter(|key| covers_key(watch, key)).cloned().collect()
    }

    /// Inserts or replaces a decoded object of a delta of `scope`.
    fn upsert_object(&mut self, object: Decoded, scope: &Scope, now: UnixMillis) {
        let key = object.key();
        self.forget_undecoded(&key);
        let seen = self.seen(scope);
        match object {
            Decoded::Pod(pod) => {
                if let Some(change) = TrackedChange::of_pod(self.state.pods.get(&key), &pod) {
                    self.persistence.journal(&key, now, change);
                }
                self.pod_index.update(&key, Some(&pod));
                let replaced =
                    is_replaced(self.state.pods.get(&key).map(|pod| &pod.meta), &pod.meta);
                let is_new = replaced || !self.state.pods.contains_key(&key);
                self.changes
                    .recorder
                    .note_pod(&self.state, &key, &pod, is_new, seen, now);
                let mut row = pod_row(&key, &pod);
                row.meters = row.meters.with_used(self.usage.tracker.used(&key));
                let restarts = self.overview.sampler.pods_mut().observe(&key, &pod, &row);
                self.overview.sampler.note_restarts(restarts);
                self.fleet
                    .tracker
                    .observe(&self.state, &key, &pod, &row, now);
                self.pods.upsert(row, scope, replaced);
                self.persistence.upsert(pod.clone());
                if let Some(detail) = self.detail.as_mut() {
                    detail
                        .note_pod_change(&key, self.state.pods.get(&key).into_iter().chain([&pod]));
                }
                let held = self.state.pods.get(&key);
                self.usage.resized |= held.is_some_and(|held| !held.has_same_size(&pod));
                self.state.upsert_pod(pod);
            }
            Decoded::ExternalSecret(external_secret) => {
                let before = self.state.external_secrets.get(&key);
                let replaced = is_replaced(before.map(|held| &held.meta), &external_secret.meta);
                if let Some(ready) = external_secret.ready_condition() {
                    let was = before.and_then(ExternalSecret::ready_condition);
                    self.changes.recorder.note_readiness(
                        &key,
                        external_secret.meta.created_at,
                        was.map(|was| Readiness::of(was).ready),
                        Readiness::of(ready),
                        seen,
                        now,
                    );
                }
                let changes = TrackedChange::of_external_secret(before, &external_secret, now);
                if let Some(old_target) = before.map(|before| target_key(&key, before)) {
                    self.note_object_change(&old_target);
                }
                self.overview.sampler.note_external_secret_changes(&changes);
                for change in changes {
                    self.eso_history.note(&key, now, &change);
                    self.persistence.journal(&key, now, change);
                }
                let row = external_secret_row(&key, &external_secret, now);
                self.external_secrets.upsert(row, scope, replaced);
                self.note_object_change(&target_key(&key, &external_secret));
                self.persistence.upsert(external_secret.clone());
                self.state.upsert_external_secret(external_secret);
                self.eso_summary_dirty = true;
            }
            Decoded::SecretStore(store) => {
                if let Some(ready) = store.ready_condition() {
                    let before = self.state.secret_stores.get(&key);
                    let was = before.and_then(SecretStore::ready_condition);
                    self.changes.recorder.note_readiness(
                        &key,
                        store.meta.created_at,
                        was.map(|was| Readiness::of(was).ready),
                        Readiness::of(ready),
                        seen,
                        now,
                    );
                }
                self.persistence.upsert(store.clone());
                self.state.upsert_secret_store(store);
                self.eso_summary_dirty = true;
            }
            Decoded::Secret(secret) => {
                self.persistence.upsert(secret.clone());
                self.state.upsert_secret(secret);
            }
            Decoded::ConfigMap(config_map) => {
                self.persistence.upsert(config_map.clone());
                self.state.upsert_config_map(config_map);
            }
            Decoded::Event(event) => self.insert_event(event, now),
        }
        self.note_object_change(&key);
        if let Some(chain) = self.chain.as_mut()
            && *chain.start() == key
        {
            chain.note_start_present();
        }
    }

    /// The metadata of a Secret tell that it was written: its resource version moved. Only
    /// a mark of it is kept, in memory ([`crate::changes`]).
    fn note_secret_change(&mut self, object: &Decoded, json: &str, scope: &Scope, now: UnixMillis) {
        #[derive(serde::Deserialize)]
        struct Wire {
            metadata: Version,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Version {
            resource_version: String,
        }
        if !matches!(object, Decoded::Secret(_)) {
            return;
        }
        let Ok(wire) = serde_json::from_str::<Wire>(json) else {
            return;
        };
        let seen = self.seen(scope);
        self.changes.recorder.note_secret(
            &object.key(),
            &wire.metadata.resource_version,
            seen,
            now,
        );
    }

    /// An object is gone for good: those a page of what changed names are recorded. A Pod
    /// that goes is the business of its workload.
    fn note_deletion(&mut self, key: &ObjectKey, scope: &Scope, now: UnixMillis) {
        if matches!(
            key.kind,
            Kind::ExternalSecret
                | Kind::SecretStore
                | Kind::ClusterSecretStore
                | Kind::Secret
                | Kind::ConfigMap
        ) {
            let seen = self.seen(scope);
            self.changes.recorder.note_deleted(key, seen, now);
        }
    }

    /// Inserts an Event through [`crate::decode_meta::RecentEvents`] (dedupe and caps).
    fn insert_event(&mut self, event: EventCompact, now: UnixMillis) {
        self.overview.sampler.note_event(&event, now);
        let involved = event.involved_key();
        self.unlisted_warnings.remove(&event.meta.key(Kind::Event));
        let stored_copy = self.persistence.has_store().then(|| event.clone());
        let insertion = self.recent_events.insert(&mut self.state, event);
        if insertion.stored() {
            if let Some(copy) = stored_copy {
                self.persistence.upsert(copy);
            }
            if let (Some(detail), Some(involved)) = (self.detail.as_mut(), &involved) {
                detail.note_event(involved);
            }
        }
        for evicted in &insertion.evicted {
            self.persistence.delete(evicted);
            self.note_object_change(evicted);
        }
        if let Some(involved) = involved {
            self.note_object_change(&involved);
        }
    }

    /// Removes an object deleted by a delta of `scope`; returns whether it existed.
    /// `event` is the deleted Event, for an Event key.
    fn remove_object(
        &mut self,
        key: &ObjectKey,
        event: Option<EventCompact>,
        scope: &Scope,
        now: UnixMillis,
    ) -> bool {
        let existed = match key.kind {
            Kind::Pod => {
                self.pod_index.update(key, None);
                self.overview.sampler.pods_mut().remove(key);
                self.fleet.tracker.remove(key);
                self.pods.remove(key, scope);
                if let Some(detail) = self.detail.as_mut() {
                    detail.note_pod_change(key, self.state.pods.get(key));
                }
                self.state.remove(key)
            }
            Kind::ExternalSecret => {
                if let Some(old_target) = self
                    .state
                    .external_secrets
                    .get(key)
                    .map(|external_secret| target_key(key, external_secret))
                {
                    self.note_object_change(&old_target);
                }
                self.external_secrets.remove(key, scope);
                self.eso_summary_dirty = true;
                self.state.remove(key)
            }
            Kind::SecretStore | Kind::ClusterSecretStore => {
                self.eso_summary_dirty = true;
                self.state.remove(key)
            }
            Kind::Event => self.remove_event(key, event),
            Kind::Secret | Kind::ConfigMap | Kind::Owner | Kind::Resource(_) => {
                self.state.remove(key)
            }
        };
        if !existed {
            return false;
        }
        if matches!(key.kind, Kind::Pod | Kind::ExternalSecret) {
            if key.kind == Kind::ExternalSecret {
                self.eso_history.note(key, now, &TrackedChange::Deleted);
            }
            self.persistence.journal(key, now, TrackedChange::Deleted);
        }
        self.persistence.delete(key);
        self.note_object_change(key);
        if let Some(chain) = self.chain.as_mut()
            && chain.start() == key
        {
            chain.note_start_deleted(now);
        }
        true
    }

    /// Removes an Event through [`crate::decode_meta::RecentEvents`].
    fn remove_event(&mut self, key: &ObjectKey, event: Option<EventCompact>) -> bool {
        let involved = self
            .state
            .events
            .get(key)
            .and_then(EventCompact::involved_key);
        let event = match event {
            Some(event) => event,
            None => event_with_key(key, &mut self.interner),
        };
        let removed = self.recent_events.remove(&mut self.state, &event);
        if removed && let Some(involved) = involved {
            self.note_object_change(&involved);
        }
        removed
    }

    /// Sets the freshness of a scope, in the state and in the store batch, and marks
    /// what depends on it.
    pub(super) fn set_scope_freshness(&mut self, scope: &Scope, freshness: Freshness) {
        if self.state.freshness.get(scope) == Some(&freshness) {
            return;
        }
        self.persistence.set_freshness(scope, &freshness);
        self.state.set_freshness(scope.clone(), freshness);
        self.note_scope_change(scope);
    }

    /// The freshness or the undecoded records of a scope changed: its table publishes
    /// new section headers, and the chain is recomputed if it crossed the scope.
    pub(super) fn note_scope_change(&mut self, scope: &Scope) {
        self.state_revision += 1;
        self.issues.tracker.note_scope(scope);
        match scope.kind {
            Kind::Pod => {
                self.pods.note_source_change(scope);
                self.fleet.coverage_changed = true;
            }
            Kind::ExternalSecret => self.external_secrets.note_source_change(scope),
            _ => {}
        }
        if let Some(chain) = self.chain.as_mut() {
            chain.note_scope_change(scope);
        }
        if let Some(detail) = self.detail.as_mut() {
            detail.note_scope_change(scope);
        }
    }

    /// An object changed: the chain is recomputed if it depends on it, the detail if it
    /// shows it.
    fn note_object_change(&mut self, key: &ObjectKey) {
        self.state_revision += 1;
        self.issues.tracker.note_object(key);
        if let Some(chain) = self.chain.as_mut() {
            chain.note_object_change(key);
        }
        if let Some(detail) = self.detail.as_mut() {
            detail.note_object_change(key);
        }
    }
}

/// Whether `now` is another object than the one held under its name (another uid). An
/// uid that is not known says nothing.
fn is_replaced(held: Option<&Meta>, now: &Meta) -> bool {
    held.is_some_and(|held| held.uid != Uid::NIL && now.uid != Uid::NIL && held.uid != now.uid)
}

/// Whether the first list of the Events of the whole cluster holds `event`
/// (`involvedObject.kind=ExternalSecret`).
fn is_of_external_secrets(event: &EventCompact) -> bool {
    event.involved.kind.as_str() == Kind::ExternalSecret.as_str()
}

/// The key of the Secret an ExternalSecret writes (the chain maps an ExternalSecret to
/// its target Secret before asking its dependencies).
fn target_key(key: &ObjectKey, external_secret: &crate::model::ExternalSecret) -> ObjectKey {
    ObjectKey {
        kind: Kind::Secret,
        namespace: key.namespace.clone(),
        name: external_secret.target_secret_name().to_string(),
    }
}

/// The key of an undecoded object, when its name could be read.
fn undecoded_key(record: &Undecoded) -> Option<ObjectKey> {
    let name = record.name.as_ref()?;
    let namespace = if record.kind.is_namespaced() {
        record
            .namespace
            .as_ref()
            .map(|namespace| namespace.to_string())
    } else {
        None
    };
    Some(ObjectKey {
        kind: record.kind,
        namespace,
        name: name.to_string(),
    })
}

/// The `kind` and `namespace` parameters of a notice about a watch.
fn scope_params(scope: &Scope) -> Params {
    let mut params = Params::new();
    params.insert(param::KIND.to_string(), scope.kind.as_str().to_string());
    if let Some(namespace) = &scope.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}
