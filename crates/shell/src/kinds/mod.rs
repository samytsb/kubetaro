//! The host side of the generic browser. Private: it names kd-core types.
//!
//! The live host owns one [`KindHost`] on its engine thread. It publishes the discovered
//! kinds and the generic table ([`kd_api::resources::KindListCell`],
//! [`kd_api::resources::KindViewCell`]), turns the commands of the UI into
//! [`KindAction`]s for its source (the I/O thread, `live_runtime::kinds_io`) and takes
//! back what it read as [`KindInput`]s.
//!
//! Rules:
//! - `OpenKind` starts the table of the kind (list, then watch or snapshot); another
//!   kind, another namespace or `CloseKind` leaves it running
//!   [`KIND_LINGER_MS`] more, so that coming back is instant; then it stops;
//! - the rows of every running table are kept (in memory only) for the relations of
//!   the generic detail;
//! - `OpenDetail` of a kind of the generic browser (or of a Secret, ConfigMap or Event
//!   the engine does not hold) is answered here: one GET of the object and its
//!   Events, then `DetailUpdated`; the YAML stays with the detail host;
//! - the detail of a cert-manager Certificate also holds the tables of its
//!   CertificateRequests, Orders and Challenges in its namespace (`Table`, metadata
//!   only, listed then watched) while it is open, then [`KIND_LINGER_MS`] more: its
//!   summary carries the issuance chain linked from their rows, and is read again when
//!   the row of the Certificate changes;
//! - answers of a stopped table or of a closed detail are ignored.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::detail::{DetailEvent, DetailSummary};
use kd_api::resources::cert_manager::{self as cm, ChainRead, IssuanceChain};
use kd_api::resources::{
    ColumnDef, GenericRow, KIND_LINGER_MS, KindList, KindListCell, KindMode, KindStatus,
    KindViewCell, ResourceId, ResourceKind,
};
use kd_api::view::TableId;
use kd_api::{
    Command, CommandMessage, Envelope, Event, EventMessage, Generation, Kind, ObjectKey, UnixMillis,
};
use kd_core::engine::{Engine, EngineChannels};
use kd_core::kinds::RelationContext;
use kd_core::kinds::cert_manager::{ChainRows, issuance_chain};
use kd_core::resources::{KindBrowser, KindFeed, ObjectOutcome, ObjectState, resource_detail_view};
use serde_json::Value;

/// One running table: a kind in a namespace (`None`: every namespace).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TableRef {
    /// The kind.
    pub(crate) kind: ResourceId,
    /// The namespace.
    pub(crate) namespace: Option<String>,
}

/// What a source must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KindAction {
    /// List, then watch or snapshot a table; answer with [`KindInput::Feed`].
    Start {
        /// The table.
        table: TableRef,
        /// Its kind.
        kind: ResourceKind,
    },
    /// Stop a table.
    Stop {
        /// The table.
        table: TableRef,
    },
    /// List a table again ("Rafraîchir").
    Refresh {
        /// The table.
        table: TableRef,
    },
    /// Read the YAML of an object of a generic kind; answer with the
    /// `DetailInput::Yaml` of the detail host, with the same request number.
    FetchYaml {
        /// Number of the YAML request of the detail host.
        request: u64,
        /// Its kind.
        kind: ResourceKind,
        /// The object.
        key: ObjectKey,
    },
    /// Read one object and its Events; answer with [`KindInput::Detail`].
    FetchDetail {
        /// Number of the request.
        request: u64,
        /// Its kind.
        kind: ResourceKind,
        /// The object.
        key: ObjectKey,
    },
}

/// What a source read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum KindInput {
    /// The discovered kinds.
    Kinds(KindList),
    /// News of a table.
    Feed {
        /// The table.
        table: TableRef,
        /// What happened.
        feed: KindFeed,
    },
    /// The answer of a detail request.
    Detail {
        /// Number of the request.
        request: u64,
        /// The object (sanitized) or the failure.
        outcome: ObjectOutcome,
        /// Its Events, newest first.
        events: Vec<DetailEvent>,
    },
}

/// The cache of one running table.
#[derive(Debug, Clone, Default)]
struct TableCache {
    columns: Vec<ColumnDef>,
    primary: usize,
    table_format: bool,
    mode: Option<KindMode>,
    status: Option<KindStatus>,
    rows: BTreeMap<ObjectKey, GenericRow>,
    /// Rows of a list in progress.
    listing: Option<BTreeMap<ObjectKey, GenericRow>>,
    /// When to stop it, once left.
    stop_at: Option<UnixMillis>,
}

/// The generic detail open now.
#[derive(Debug, Clone)]
struct OpenDetail {
    key: ObjectKey,
    kind: ResourceKind,
    request: u64,
    object: Option<Result<Value, ()>>,
    events: Vec<DetailEvent>,
    dirty: bool,
    /// A Certificate: the tables of its issuance chain, held while it is open.
    chain: Option<ChainTables>,
}

/// One kind of the issuance chain of an open Certificate: `plural.group`, and its
/// table in the namespace of the Certificate (`None`: not served, or without `list`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChainTable {
    resource: String,
    table: Option<TableRef>,
}

/// The tables of the issuance chain of an open Certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChainTables {
    requests: ChainTable,
    orders: ChainTable,
    challenges: ChainTable,
}

impl ChainTables {
    /// The tables held (those served).
    fn tables(&self) -> impl Iterator<Item = &TableRef> {
        [&self.requests, &self.orders, &self.challenges]
            .into_iter()
            .filter_map(|chain| chain.table.as_ref())
    }

    fn holds(&self, table: &TableRef) -> bool {
        self.tables().any(|held| held == table)
    }
}

/// The generic browser of one host.
#[derive(Debug)]
pub(crate) struct KindHost {
    list: KindListCell,
    view: KindViewCell,
    kinds: KindList,
    browser: KindBrowser,
    open: Option<TableRef>,
    caches: BTreeMap<TableRef, TableCache>,
    detail: Option<OpenDetail>,
    last_request: u64,
    kinds_changed: bool,
    connected: bool,
    pending: Vec<KindAction>,
    /// Increases each time the rows of a table change or a table stops (the command
    /// palette builds its index again then).
    revision: u64,
}

/// Whether a command is for the generic browser (its table commands included).
pub(crate) fn is_kind_command(command: &Command) -> bool {
    match command {
        Command::OpenKind { .. }
        | Command::CloseKind
        | Command::SetKindNamespace { .. }
        | Command::Refresh => true,
        Command::SetFilter { table, .. }
        | Command::SetView { table, .. }
        | Command::SetSort { table, .. }
        | Command::Select { table, .. }
        | Command::ScrollStateChanged { table, .. }
        | Command::Reorder { table } => *table == TableId::Resources,
        _ => false,
    }
}

impl KindHost {
    /// The generic browser of the host of `channels`, with the kinds known before
    /// discovery (`connected`: the source can read the cluster now).
    pub(crate) fn new(channels: &EngineChannels, kinds: KindList, connected: bool) -> Self {
        let host = KindHost {
            list: channels.kind_list(),
            view: channels.kind_view(),
            kinds,
            browser: KindBrowser::new(),
            open: None,
            caches: BTreeMap::new(),
            detail: None,
            last_request: 0,
            kinds_changed: true,
            connected,
            pending: Vec::new(),
            revision: 0,
        };
        host.list.publish(host.kinds.clone());
        host
    }

    /// Increases each time the rows of a table change or a table stops.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The rows every running table holds now, each with the columns of its table
    /// (a row can sit in two tables: the caller keeps one per key).
    pub(crate) fn held_rows(&self) -> impl Iterator<Item = (&[ColumnDef], &GenericRow)> {
        self.caches.values().flat_map(|cache| {
            cache
                .rows
                .values()
                .map(move |row| (cache.columns.as_slice(), row))
        })
    }

    /// Whether a table of `kind` runs now (its rows are in [`KindHost::held_rows`]).
    pub(crate) fn holds_kind(&self, kind: ResourceId) -> bool {
        self.caches.keys().any(|table| table.kind == kind)
    }

    /// The discovered kinds (the built-in ones before discovery).
    pub(crate) fn kinds(&self) -> &KindList {
        &self.kinds
    }

    /// The object of the generic detail open now, when it is `key` and was read.
    pub(crate) fn detail_object(&self, key: &ObjectKey) -> Option<&Value> {
        let detail = self.detail.as_ref().filter(|detail| &detail.key == key)?;
        match &detail.object {
            Some(Ok(object)) => Some(object),
            _ => None,
        }
    }

    /// Takes the actions queued for the source.
    pub(crate) fn take_actions(&mut self) -> Vec<KindAction> {
        std::mem::take(&mut self.pending)
    }

    /// The source can read the cluster again (`true`, every running table starts
    /// again) or not any more (`false`, the open table says "hors ligne").
    pub(crate) fn set_connected(&mut self, connected: bool) {
        if connected == self.connected {
            return;
        }
        self.connected = connected;
        if connected {
            for table in self.caches.keys().cloned().collect::<Vec<_>>() {
                if let Some(kind) = self.kinds.get(table.kind).cloned() {
                    self.pending.push(KindAction::Start { table, kind });
                }
            }
            if let Some(detail) = &self.detail {
                self.pending.push(KindAction::FetchDetail {
                    request: detail.request,
                    kind: detail.kind.clone(),
                    key: detail.key.clone(),
                });
            }
            // The held tables of a chain have a cache: started again above.
        } else if self.open.is_some() {
            self.browser.apply(KindFeed::Status(KindStatus::Offline));
        }
    }

    /// Handles a command of the generic browser ([`is_kind_command`]).
    pub(crate) fn handle(&mut self, message: &CommandMessage, now: UnixMillis) {
        match &message.body {
            Command::OpenKind { kind } => {
                let namespace = self.browser.namespace().map(str::to_string);
                let same_kind = self.open.as_ref().map(|open| open.kind) == Some(*kind);
                self.open_table(*kind, if same_kind { namespace } else { None }, now);
            }
            Command::CloseKind => {
                self.leave_open(now);
                self.browser.close();
            }
            Command::SetKindNamespace { namespace } => {
                if let Some(open) = self.open.clone() {
                    self.open_table(open.kind, namespace.clone(), now);
                }
            }
            Command::Refresh => {
                if let Some(table) = self.open.clone() {
                    self.pending.push(KindAction::Refresh { table });
                }
            }
            _ => {
                self.browser.handle_command(message);
            }
        }
    }

    fn open_table(&mut self, kind: ResourceId, namespace: Option<String>, now: UnixMillis) {
        let Some(resource) = self.kinds.get(kind).cloned() else {
            return;
        };
        let namespace = namespace.filter(|_| resource.namespaced);
        let table = TableRef { kind, namespace };
        if self.open.as_ref() == Some(&table) {
            return;
        }
        self.leave_open(now);
        self.browser.open(resource.clone(), table.namespace.clone());
        match self.caches.get_mut(&table) {
            Some(cache) => {
                // Still running: show what it holds at once.
                cache.stop_at = None;
                let cache = cache.clone();
                replay_into(&mut self.browser, &cache);
            }
            None => {
                self.caches.insert(table.clone(), TableCache::default());
                if self.connected {
                    self.pending.push(KindAction::Start {
                        table: table.clone(),
                        kind: resource,
                    });
                } else {
                    self.browser.apply(KindFeed::Status(KindStatus::Offline));
                }
            }
        }
        self.open = Some(table);
    }

    fn leave_open(&mut self, now: UnixMillis) {
        if let Some(table) = self.open.take()
            && let Some(cache) = self.caches.get_mut(&table)
        {
            cache.stop_at = Some(now + KIND_LINGER_MS);
        }
    }

    /// Whether the detail of `key` is answered here, not by the engine: a kind of the
    /// generic browser, an Event of a generic table, or a Secret, a ConfigMap or an ESO
    /// object of a generic table that the engine does not hold.
    pub(crate) fn answers_detail(&self, key: &ObjectKey, engine: &Engine) -> bool {
        match key.kind {
            Kind::Resource(_) => true,
            // A row of the "Événements" table: the generic detail (type, reason,
            // involved object) says more than the engine's, even for an Event it holds.
            Kind::Event => self
                .caches
                .values()
                .any(|cache| cache.rows.contains_key(key)),
            // A row of a generic table that the engine does not hold (an ESO kind
            // listed with the custom resources too).
            Kind::Secret
            | Kind::ConfigMap
            | Kind::ExternalSecret
            | Kind::SecretStore
            | Kind::ClusterSecretStore => {
                !engine.state().contains(key)
                    && self
                        .caches
                        .values()
                        .any(|cache| cache.rows.contains_key(key))
            }
            _ => false,
        }
    }

    /// Opens the generic detail of `key` ([`KindHost::answers_detail`]); a Certificate
    /// holds the tables of its issuance chain (those of the previous detail that it does
    /// not hold linger, then stop).
    pub(crate) fn open_detail(&mut self, key: &ObjectKey, now: UnixMillis) {
        if self.detail.as_ref().map(|detail| &detail.key) == Some(key) {
            if let Some(detail) = &mut self.detail {
                detail.dirty = true;
            }
            return;
        }
        let previous = self.detail.take().and_then(|detail| detail.chain);
        let Some(kind) = self.kind_of_key(key) else {
            self.release(previous.as_ref(), None, now);
            return;
        };
        let chain = self.chain_tables(&kind, key);
        if let Some(chain) = &chain {
            for table in chain.tables().cloned().collect::<Vec<_>>() {
                self.hold(&table);
            }
        }
        self.release(previous.as_ref(), chain.as_ref(), now);
        self.last_request += 1;
        let request = self.last_request;
        self.detail = Some(OpenDetail {
            key: key.clone(),
            kind: kind.clone(),
            request,
            object: None,
            events: Vec::new(),
            dirty: true,
            chain,
        });
        if self.connected {
            self.pending.push(KindAction::FetchDetail {
                request,
                kind,
                key: key.clone(),
            });
        }
    }

    /// The source action of a YAML request of the detail host for an object answered
    /// here (see [`KindHost::answers_detail`]); `None` for any other action.
    pub(crate) fn yaml_action(
        &self,
        action: &crate::detail::DetailAction,
        engine: &Engine,
    ) -> Option<KindAction> {
        let crate::detail::DetailAction::FetchYaml { request, key } = action else {
            return None;
        };
        if !self.answers_detail(key, engine) {
            return None;
        }
        Some(KindAction::FetchYaml {
            request: *request,
            kind: self.kind_of_key(key)?,
            key: key.clone(),
        })
    }

    /// Closes the generic detail (another detail, `CloseDetail`): the tables of its
    /// chain linger, then stop.
    pub(crate) fn close_detail(&mut self, now: UnixMillis) {
        let previous = self.detail.take().and_then(|detail| detail.chain);
        self.release(previous.as_ref(), None, now);
    }

    /// The tables of the issuance chain of `key`, when it is a cert-manager Certificate
    /// in a namespace.
    fn chain_tables(&self, kind: &ResourceKind, key: &ObjectKey) -> Option<ChainTables> {
        if kind.group != cm::GROUP || kind.plural != cm::CERTIFICATES {
            return None;
        }
        let namespace = key.namespace.clone()?;
        let chain_table = |id: ResourceId, plural: &str, group: &str| ChainTable {
            resource: format!("{plural}.{group}"),
            table: self
                .kinds
                .get(id)
                .filter(|kind| kind.can_list && kind.namespaced)
                .map(|kind| TableRef {
                    kind: kind.id,
                    namespace: Some(namespace.clone()),
                }),
        };
        Some(ChainTables {
            requests: chain_table(
                cm::certificate_requests(),
                cm::CERTIFICATE_REQUESTS,
                cm::GROUP,
            ),
            orders: chain_table(cm::orders(), cm::ORDERS, cm::ACME_GROUP),
            challenges: chain_table(cm::challenges(), cm::CHALLENGES, cm::ACME_GROUP),
        })
    }

    /// Keeps `table` running (starts it when it does not run).
    fn hold(&mut self, table: &TableRef) {
        if let Some(cache) = self.caches.get_mut(table) {
            cache.stop_at = None;
            return;
        }
        let Some(kind) = self.kinds.get(table.kind).cloned() else {
            return;
        };
        self.caches.insert(table.clone(), TableCache::default());
        if self.connected {
            self.pending.push(KindAction::Start {
                table: table.clone(),
                kind,
            });
        }
    }

    /// Lets the tables of `previous` linger, except those `keep` holds and the open one.
    fn release(
        &mut self,
        previous: Option<&ChainTables>,
        keep: Option<&ChainTables>,
        now: UnixMillis,
    ) {
        let Some(previous) = previous else {
            return;
        };
        for table in previous.tables() {
            if keep.is_some_and(|keep| keep.holds(table)) || self.open.as_ref() == Some(table) {
                continue;
            }
            if let Some(cache) = self.caches.get_mut(table) {
                cache.stop_at = Some(now + KIND_LINGER_MS);
            }
        }
    }

    /// The kind of the objects of `key`: the discovered kind of a generic key, the
    /// kind of an engine key from discovery (`None`: not served, or an owner).
    pub(crate) fn kind_of_key(&self, key: &ObjectKey) -> Option<ResourceKind> {
        match key.kind {
            Kind::Resource(id) => self.kinds.get(id).cloned(),
            other => self.kinds.by_kind(other).cloned(),
        }
    }

    /// Applies what the source read.
    pub(crate) fn apply(&mut self, input: KindInput) {
        match input {
            KindInput::Kinds(list) => {
                if list != self.kinds {
                    self.kinds = list;
                    self.kinds_changed = true;
                    self.list.publish(self.kinds.clone());
                }
            }
            KindInput::Feed { table, feed } => self.apply_feed(table, feed),
            KindInput::Detail {
                request,
                outcome,
                events,
            } => {
                let Some(detail) = &mut self.detail else {
                    return;
                };
                if detail.request != request {
                    return;
                }
                match outcome {
                    ObjectOutcome::Found(object) => {
                        detail.object = Some(Ok(object));
                        detail.events = events;
                    }
                    ObjectOutcome::Absent => {
                        detail.object = Some(Err(()));
                        detail.events = events;
                    }
                    // A refused or failed read keeps what was shown: the table row on a
                    // first read, the last object read on a later one.
                    ObjectOutcome::Forbidden(_) | ObjectOutcome::Failed(_) => {}
                }
                detail.dirty = true;
            }
        }
    }

    fn apply_feed(&mut self, table: TableRef, feed: KindFeed) {
        let Some(cache) = self.caches.get_mut(&table) else {
            // A table stopped meanwhile.
            return;
        };
        update_cache(cache, &feed);
        self.revision += 1;
        if let Some(detail) = &mut self.detail {
            let own_row = matches!(&feed, KindFeed::Upsert(row) if row.key == detail.key);
            let chain = detail.chain.as_ref();
            if own_row || chain.is_some_and(|chain| chain.holds(&table)) {
                detail.dirty = true;
            }
            // A Certificate changed: read it again, so that its summary agrees with the
            // chain (watched); the last object stays shown meanwhile.
            if own_row && chain.is_some() && self.connected {
                self.last_request += 1;
                detail.request = self.last_request;
                self.pending.push(KindAction::FetchDetail {
                    request: detail.request,
                    kind: detail.kind.clone(),
                    key: detail.key.clone(),
                });
            }
        }
        if self.open.as_ref() == Some(&table) {
            self.browser.apply(feed);
        }
    }

    /// One tick: stops the tables left long enough, publishes the table and the detail.
    /// Returns whether an event was sent.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        engine: &Engine,
        channels: &EngineChannels,
    ) -> bool {
        let held = self
            .detail
            .as_ref()
            .and_then(|detail| detail.chain.as_ref());
        let expired: Vec<TableRef> = self
            .caches
            .iter()
            .filter(|(table, cache)| {
                cache.stop_at.is_some_and(|at| now >= at)
                    && !held.is_some_and(|held| held.holds(table))
            })
            .map(|(table, _)| table.clone())
            .collect();
        for table in expired {
            self.caches.remove(&table);
            self.revision += 1;
            self.pending.push(KindAction::Stop { table });
        }
        let generation = engine.generation();
        let mut sent = false;
        if self.kinds_changed {
            self.kinds_changed = false;
            sent |= send(channels, generation, Event::KindsUpdated);
        }
        self.browser.set_context_gen(generation.context_gen);
        let published = self.browser.publish(&self.view, now, false);
        let view_generation = Generation {
            context_gen: generation.context_gen,
            view_gen: self.browser.view_gen(),
        };
        if published.header
            && let Some(kind) = self.browser.kind().map(|kind| kind.id)
        {
            sent |= send(channels, view_generation, Event::KindTableUpdated { kind });
        }
        if published.rows || published.header {
            sent |= send(
                channels,
                view_generation,
                Event::ViewPublished {
                    table: TableId::Resources,
                },
            );
        }
        sent |= self.publish_detail(now, engine, channels);
        sent
    }

    fn publish_detail(
        &mut self,
        now: UnixMillis,
        engine: &Engine,
        channels: &EngineChannels,
    ) -> bool {
        let Some(detail) = &mut self.detail else {
            return false;
        };
        if !detail.dirty {
            return false;
        }
        detail.dirty = false;
        // A row can sit in two tables (all namespaces, and one namespace held by a
        // chain): once.
        let mut seen = BTreeSet::new();
        let rows: Vec<GenericRow> = self
            .caches
            .values()
            .flat_map(|cache| cache.rows.values())
            .filter(|row| seen.insert(row.key.clone()))
            .cloned()
            .collect();
        let context = RelationContext {
            state: engine.state(),
            pods: engine.pod_index(),
            kinds: &self.kinds,
            rows: &rows,
        };
        let object = match &detail.object {
            None => ObjectState::Loading,
            Some(Ok(object)) => ObjectState::Found(object),
            Some(Err(())) => ObjectState::Absent,
        };
        let mut view = resource_detail_view(
            &detail.kind,
            &detail.key,
            object,
            detail.events.clone(),
            &context,
            now,
        );
        if let (Some(chain), DetailSummary::Resource(summary)) = (&detail.chain, &mut view.summary)
        {
            let uid = match &detail.object {
                Some(Ok(object)) => object
                    .pointer("/metadata/uid")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                _ => rows
                    .iter()
                    .find(|row| row.key == detail.key)
                    .and_then(|row| row.uid.clone()),
            };
            if let Some(uid) = uid {
                summary.issuance = Some(Box::new(issuance_of(chain, &uid, &self.caches)));
            }
        }
        send(
            channels,
            engine.generation(),
            Event::DetailUpdated {
                detail: Box::new(view),
            },
        )
    }
}

/// The issuance chain of the Certificate of uid `certificate`, from the rows of the
/// tables its detail holds.
fn issuance_of(
    chain: &ChainTables,
    certificate: &str,
    caches: &BTreeMap<TableRef, TableCache>,
) -> IssuanceChain {
    issuance_chain(
        certificate,
        &chain_rows(&chain.requests, caches),
        &chain_rows(&chain.orders, caches),
        &chain_rows(&chain.challenges, caches),
    )
}

/// One table of a chain as [`issuance_chain`] reads it.
fn chain_rows<'a>(chain: &ChainTable, caches: &'a BTreeMap<TableRef, TableCache>) -> ChainRows<'a> {
    let empty = |read: ChainRead| ChainRows {
        read,
        columns: &[],
        rows: Vec::new(),
    };
    let Some(table) = &chain.table else {
        return empty(ChainRead::Unavailable {
            resource: chain.resource.clone(),
        });
    };
    let Some(cache) = caches.get(table) else {
        return empty(ChainRead::Loading);
    };
    let read = match (&cache.status, &cache.mode) {
        (Some(KindStatus::Forbidden { verb }), _) => ChainRead::Forbidden {
            verb: verb.clone(),
            resource: chain.resource.clone(),
        },
        (_, Some(_)) => ChainRead::Listed,
        (Some(KindStatus::Failed { code }), None) => ChainRead::Failed { code: *code },
        _ => ChainRead::Loading,
    };
    ChainRows {
        read,
        columns: &cache.columns,
        rows: cache.rows.values().collect(),
    }
}

/// Sends an event; a full channel drops it (the UI reads the cells again on the next
/// one).
fn send(channels: &EngineChannels, generation: Generation, body: Event) -> bool {
    let message: EventMessage = Envelope { generation, body };
    channels.try_send_event(message)
}

/// Applies one feed to the cache of its table.
fn update_cache(cache: &mut TableCache, feed: &KindFeed) {
    match feed {
        KindFeed::ListStarted => cache.listing = Some(BTreeMap::new()),
        KindFeed::Columns {
            columns,
            primary,
            table_format,
        } => {
            cache.columns = columns.clone();
            cache.primary = *primary;
            cache.table_format = *table_format;
        }
        KindFeed::Rows(rows) => {
            let target = cache.listing.as_mut().unwrap_or(&mut cache.rows);
            for row in rows {
                target.insert(row.key.clone(), row.clone());
            }
        }
        KindFeed::ListDone { mode } => {
            if let Some(listed) = cache.listing.take() {
                cache.rows = listed;
            }
            cache.mode = Some(mode.clone());
            cache.status = Some(KindStatus::Ok);
        }
        KindFeed::Upsert(row) => {
            cache.rows.insert(row.key.clone(), row.clone());
        }
        KindFeed::Delete(key) => {
            cache.rows.remove(key);
        }
        KindFeed::Status(status) => cache.status = Some(status.clone()),
    }
}

/// Shows the content of a running table in a browser that just opened it.
fn replay_into(browser: &mut KindBrowser, cache: &TableCache) {
    browser.apply(KindFeed::ListStarted);
    browser.apply(KindFeed::Columns {
        columns: cache.columns.clone(),
        primary: cache.primary,
        table_format: cache.table_format,
    });
    browser.apply(KindFeed::Rows(cache.rows.values().cloned().collect()));
    if let Some(mode) = &cache.mode {
        browser.apply(KindFeed::ListDone { mode: mode.clone() });
    }
    if let Some(status) = &cache.status
        && *status != KindStatus::Ok
    {
        browser.apply(KindFeed::Status(status.clone()));
    }
}

impl KindHost {
    /// Handles a command of the generic browser ([`is_kind_command`]); returns
    /// `false` for any other command.
    pub(crate) fn intercept(&mut self, message: &CommandMessage, now: UnixMillis) -> bool {
        if !is_kind_command(&message.body) {
            return false;
        }
        self.handle(message, now);
        true
    }

    /// The command the engine must handle for `message`: an `OpenDetail` answered here
    /// becomes a `CloseDetail` for the engine (its own detail must not answer
    /// "introuvable"); any other `OpenDetail` or `CloseDetail` closes the generic
    /// detail.
    pub(crate) fn engine_command(
        &mut self,
        message: &CommandMessage,
        engine: &Engine,
        now: UnixMillis,
    ) -> CommandMessage {
        match &message.body {
            Command::OpenDetail { key } if self.answers_detail(key, engine) => {
                self.open_detail(key, now);
                CommandMessage {
                    generation: message.generation,
                    body: Command::CloseDetail,
                }
            }
            Command::OpenDetail { .. } | Command::CloseDetail => {
                self.close_detail(now);
                message.clone()
            }
            _ => message.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use kd_api::view::{SortColumn, SortDirection, SortSpec};
    use kd_core::discovery::{DiscoveredResource, build_kind_list};
    use kd_core::engine::EngineConfig;
    use kd_core::kinds::builtin_kinds;
    use kd_core::model::time::format_rfc3339;
    use kd_core::resources::{TableConverter, parse_table_with, sanitize_object};
    use serde_json::json;

    use super::*;

    const NOW: UnixMillis = 1_800_000_000_000;

    const DAY: i64 = 86_400_000;

    /// The kinds the live host holds once discovery found cert-manager: every kind of
    /// the six groups and the cert-manager kinds, built as discovery builds them.
    fn discovered_kinds() -> KindList {
        let served = |group: &str, version: &str, plural: &str, kind: &str, namespaced: bool| {
            DiscoveredResource {
                group: group.to_string(),
                version: version.to_string(),
                plural: plural.to_string(),
                kind: kind.to_string(),
                namespaced,
                verbs: ["get", "list", "watch"].map(str::to_string).to_vec(),
            }
        };
        let builtin = builtin_kinds();
        let resources: Vec<DiscoveredResource> = builtin
            .iter()
            .map(|kind| {
                served(
                    &kind.group,
                    &kind.version,
                    &kind.plural,
                    &kind.name,
                    kind.namespaced,
                )
            })
            .chain(kd_core::kinds::cert_manager::KINDS.iter().map(|kind| {
                served(
                    kind.group,
                    kind.version,
                    kind.plural,
                    kind.kind,
                    kind.namespaced,
                )
            }))
            .collect();
        build_kind_list(&resources, NOW)
    }

    fn host() -> (KindHost, Engine, EngineChannels) {
        let channels = EngineChannels::new(256);
        let engine =
            Engine::with_channels(EngineConfig::default(), &channels, 1, NOW).expect("engine");
        let kinds = KindHost::new(&channels, discovered_kinds(), true);
        (kinds, engine, channels)
    }

    /// Feeds the list of `table` as `kinds_io` does (`run_table`): the server `Table`
    /// `body` through the converter of its kind, then a watch.
    fn listed(kinds: &mut KindHost, table: &TableRef, body: &Value) {
        let kind = kinds.kinds.get(table.kind).cloned().expect("a served kind");
        let mut converter = TableConverter::new(kind);
        let page = parse_table_with(body.to_string().as_bytes(), converter.status_columns())
            .expect("a Table");
        if let Some(columns) = &page.columns {
            converter.set_columns(columns.clone());
        }
        converter.set_now(NOW);
        let feeds = [
            KindFeed::ListStarted,
            KindFeed::Columns {
                columns: converter.columns().to_vec(),
                primary: converter.primary_columns(),
                table_format: true,
            },
            KindFeed::Rows(converter.rows(&page)),
            KindFeed::ListDone {
                mode: KindMode::Watching,
            },
        ];
        for feed in feeds {
            kinds.apply(KindInput::Feed {
                table: table.clone(),
                feed,
            });
        }
    }

    /// A server `Table`: its columns (name, type, priority) and its rows (the array of
    /// the cells, then the metadata of the object).
    fn server_table(columns: &[(&str, &str, u32)], rows: Vec<(Value, Value)>) -> Value {
        let columns: Vec<Value> = columns
            .iter()
            .map(|(name, column_type, priority)| {
                let format = if *name == "Name" { "name" } else { "" };
                json!({"name": name, "type": column_type, "format": format, "priority": priority})
            })
            .collect();
        let rows: Vec<Value> = rows
            .into_iter()
            .map(|(cells, metadata)| {
                json!({"cells": cells, "object": {"kind": "PartialObjectMetadata",
                    "apiVersion": "meta.k8s.io/v1", "metadata": metadata}})
            })
            .collect();
        json!({"kind": "Table", "apiVersion": "meta.k8s.io/v1",
            "metadata": {"resourceVersion": "7"}, "columnDefinitions": columns, "rows": rows})
    }

    /// The metadata of a row: `owner` is the kind, name and uid of its controller.
    fn metadata(
        name: &str,
        namespace: &str,
        uid: &str,
        owner: Option<(&str, &str, &str)>,
        created_at: UnixMillis,
    ) -> Value {
        let owners: Vec<Value> = owner
            .into_iter()
            .map(|(kind, name, uid)| {
                json!({"apiVersion": "cert-manager.io/v1", "kind": kind, "name": name,
                    "uid": uid, "controller": true})
            })
            .collect();
        json!({"name": name, "namespace": namespace, "uid": uid,
            "creationTimestamp": format_rfc3339(created_at).unwrap_or_default(),
            "ownerReferences": owners})
    }

    /// The request number of the `FetchDetail` among `actions`.
    fn fetch_request(actions: &[KindAction]) -> Option<u64> {
        actions.iter().find_map(|action| match action {
            KindAction::FetchDetail { request, .. } => Some(*request),
            _ => None,
        })
    }

    /// The summary of the last generic detail of `key` sent on `events`.
    fn summary_of(
        events: &crossbeam_channel::Receiver<EventMessage>,
        key: &ObjectKey,
    ) -> Option<kd_api::resources::ResourceSummary> {
        let mut found = None;
        while let Ok(message) = events.try_recv() {
            if let Event::DetailUpdated { detail } = message.body
                && &detail.key == key
                && let DetailSummary::Resource(summary) = detail.summary
            {
                found = Some(summary);
            }
        }
        found
    }

    fn detail(key: &ObjectKey) -> CommandMessage {
        CommandMessage {
            generation: Generation::default(),
            body: Command::OpenDetail { key: key.clone() },
        }
    }

    fn certificate(namespace: &str, name: &str) -> ObjectKey {
        ObjectKey {
            kind: Kind::Resource(cm::certificates()),
            namespace: Some(namespace.to_string()),
            name: name.to_string(),
        }
    }

    fn started(actions: &[KindAction]) -> Vec<TableRef> {
        actions
            .iter()
            .filter_map(|action| match action {
                KindAction::Start { table, .. } => Some(table.clone()),
                _ => None,
            })
            .collect()
    }

    fn stopped(actions: &[KindAction]) -> usize {
        actions
            .iter()
            .filter(|action| matches!(action, KindAction::Stop { .. }))
            .count()
    }

    #[test]
    fn a_certificate_holds_the_tables_of_its_chain_while_it_is_open() {
        let (mut kinds, engine, channels) = host();
        let events = channels.ui_handles().events;
        let checkout = certificate("checkout", "checkout-web-tls");
        kinds.engine_command(&detail(&checkout), &engine, NOW);
        let actions = kinds.take_actions();
        let request = fetch_request(&actions).expect("a FetchDetail");
        let tables = started(&actions);
        assert_eq!(
            tables.iter().map(|table| table.kind).collect::<Vec<_>>(),
            [cm::certificate_requests(), cm::orders(), cm::challenges()]
        );
        assert!(
            tables
                .iter()
                .all(|table| table.namespace.as_deref() == Some("checkout"))
        );

        // The held tables list as `kinds_io` feeds them: two requests of the Certificate
        // (the newest one failed) and a newer one of another Certificate; the Order of
        // the newest request, and its Challenge.
        let certificate_uid = "uid-checkout-web-tls";
        let owner = |kind, name, uid| Some((kind, name, uid));
        let requests = server_table(
            &[
                ("Name", "string", 0),
                (cm::columns::APPROVED, "string", 0),
                (cm::columns::DENIED, "string", 0),
                (cm::columns::READY, "string", 0),
                (cm::columns::ISSUER, "string", 0),
                ("Requester", "string", 0),
                (cm::columns::STATUS, "string", 1),
                ("Age", "date", 0),
            ],
            vec![
                (
                    json!([
                        "checkout-web-tls-3",
                        "True",
                        "",
                        "True",
                        "letsencrypt-prod",
                        "system:serviceaccount:cert-manager:cert-manager",
                        "Certificate fetched from issuer successfully",
                        "90d"
                    ]),
                    metadata(
                        "checkout-web-tls-3",
                        "checkout",
                        "uid-request-3",
                        owner("Certificate", "checkout-web-tls", certificate_uid),
                        NOW - 90 * DAY,
                    ),
                ),
                (
                    json!([
                        "checkout-web-tls-4",
                        "True",
                        "",
                        "False",
                        "letsencrypt-prod",
                        "system:serviceaccount:cert-manager:cert-manager",
                        "Waiting on certificate issuance from order checkout/checkout-web-tls-4-2817436545: \"invalid\"",
                        "2d"
                    ]),
                    metadata(
                        "checkout-web-tls-4",
                        "checkout",
                        "uid-request-4",
                        owner("Certificate", "checkout-web-tls", certificate_uid),
                        NOW - 2 * DAY,
                    ),
                ),
                (
                    json!([
                        "checkout-api-tls-1",
                        "True",
                        "",
                        "True",
                        "letsencrypt-prod",
                        "system:serviceaccount:cert-manager:cert-manager",
                        "Certificate fetched from issuer successfully",
                        "1d"
                    ]),
                    metadata(
                        "checkout-api-tls-1",
                        "checkout",
                        "uid-api-request-1",
                        owner("Certificate", "checkout-api-tls", "uid-checkout-api-tls"),
                        NOW - DAY,
                    ),
                ),
            ],
        );
        let orders = server_table(
            &[
                ("Name", "string", 0),
                (cm::columns::STATE, "string", 0),
                (cm::columns::ISSUER, "string", 1),
                (cm::columns::REASON, "string", 1),
                ("Age", "date", 0),
            ],
            vec![(
                json!([
                    "checkout-web-tls-4-2817436545",
                    "invalid",
                    "letsencrypt-prod",
                    "",
                    "2d"
                ]),
                metadata(
                    "checkout-web-tls-4-2817436545",
                    "checkout",
                    "uid-order-4",
                    owner("CertificateRequest", "checkout-web-tls-4", "uid-request-4"),
                    NOW - 2 * DAY,
                ),
            )],
        );
        let challenges = server_table(
            &[
                ("Name", "string", 0),
                (cm::columns::STATE, "string", 0),
                (cm::columns::DOMAIN, "string", 0),
                ("Age", "date", 0),
                (cm::columns::REASON, "string", 1),
            ],
            vec![(
                json!([
                    "checkout-web-tls-4-2817436545-1404727390",
                    "invalid",
                    "shop.example.com",
                    "2d",
                    "Waiting for HTTP-01 challenge propagation: wrong status code '404', expected '200'"
                ]),
                metadata(
                    "checkout-web-tls-4-2817436545-1404727390",
                    "checkout",
                    "uid-challenge-4",
                    owner("Order", "checkout-web-tls-4-2817436545", "uid-order-4"),
                    NOW - 2 * DAY,
                ),
            )],
        );
        listed(&mut kinds, &tables[0], &requests);
        listed(&mut kinds, &tables[1], &orders);
        listed(&mut kinds, &tables[2], &challenges);
        // The answer of the GET: the Certificate (its uid links the chain).
        let mut object = json!({"apiVersion": "cert-manager.io/v1", "kind": "Certificate",
            "metadata": {"name": "checkout-web-tls", "namespace": "checkout", "uid": certificate_uid},
            "spec": {"secretName": "checkout-web-tls", "dnsNames": ["shop.example.com"],
                "issuerRef": {"kind": "ClusterIssuer", "name": "letsencrypt-prod"}},
            "status": {"conditions": [{"type": "Ready", "status": "False", "reason": "Expired",
                "message": "Certificate expired"}]}});
        sanitize_object(&mut object, false);
        kinds.apply(KindInput::Detail {
            request,
            outcome: ObjectOutcome::Found(object),
            events: Vec::new(),
        });
        kinds.tick(NOW + 1, &engine, &channels);
        let summary = summary_of(&events, &checkout).expect("the detail of the Certificate");
        let chain = summary.issuance.expect("its issuance chain");
        assert_eq!(chain.requests_read, ChainRead::Listed);
        assert_eq!(chain.orders_read, ChainRead::Listed);
        assert_eq!(chain.challenges_read, ChainRead::Listed);
        // The failing renewal: the newest request, its invalid Order, its invalid
        // Challenge.
        let request = chain.request.as_ref().expect("a request");
        assert_eq!(request.key.name, "checkout-web-tls-4");
        assert_eq!(request.ready.as_deref(), Some("False"));
        assert_eq!(chain.older_requests, 1);
        let order = chain.order.as_ref().expect("an order");
        assert!(order.key.name.starts_with("checkout-web-tls-4-"));
        assert_eq!(order.state.as_deref(), Some("invalid"));
        assert_eq!(chain.challenges.len(), 1);
        assert_eq!(
            chain.challenges[0].domain.as_deref(),
            Some("shop.example.com")
        );
        assert_eq!(chain.challenges[0].state.as_deref(), Some("invalid"));
        // Held: never stopped while the detail stays open.
        kinds.tick(NOW + 3 * KIND_LINGER_MS, &engine, &channels);
        assert_eq!(stopped(&kinds.take_actions()), 0);
        // Another Certificate of the namespace keeps them, starts nothing.
        let api = certificate("checkout", "checkout-api-tls");
        kinds.engine_command(&detail(&api), &engine, NOW);
        assert!(started(&kinds.take_actions()).is_empty());
        kinds.tick(NOW + 3 * KIND_LINGER_MS, &engine, &channels);
        assert_eq!(stopped(&kinds.take_actions()), 0);
        // Closed: they linger, then stop.
        let close = CommandMessage {
            generation: Generation::default(),
            body: Command::CloseDetail,
        };
        let at = NOW + 4 * KIND_LINGER_MS;
        kinds.engine_command(&close, &engine, at);
        kinds.tick(at + KIND_LINGER_MS - 1, &engine, &channels);
        assert_eq!(stopped(&kinds.take_actions()), 0);
        kinds.tick(at + KIND_LINGER_MS, &engine, &channels);
        assert_eq!(stopped(&kinds.take_actions()), 3);
    }

    /// A row of a generic table opens its detail with one GET: the Deployments listed
    /// as `kinds_io` feeds them give their columns and take a sort; the detail of a row
    /// asks one `FetchDetail`, and its answer gives the generic summary.
    #[test]
    fn a_generic_row_opens_its_detail_with_one_fetch() {
        let (mut kinds, engine, channels) = host();
        let events = channels.ui_handles().events;
        let deployments = ResourceId::of("apps", "deployments");
        let open = CommandMessage {
            generation: Generation::default(),
            body: Command::OpenKind { kind: deployments },
        };
        assert!(kinds.intercept(&open, NOW));
        let actions = kinds.take_actions();
        let table = match actions.as_slice() {
            [KindAction::Start { table, kind }] if kind.id == deployments => table.clone(),
            other => panic!("{other:?}"),
        };
        let row = |name: &str, ready: &str, up_to_date: i64, number: u64| {
            (
                json!([
                    name,
                    ready,
                    up_to_date,
                    up_to_date,
                    "10d",
                    "app",
                    format!("{name}:1"),
                    format!("app={name}")
                ]),
                json!({"name": name, "namespace": "payments",
                    "uid": format!("00000000-0000-4000-8000-{number:012x}"),
                    "creationTimestamp": format_rfc3339(NOW - 10 * DAY).unwrap_or_default()}),
            )
        };
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Ready", "string", 0),
                ("Up-to-date", "integer", 0),
                ("Available", "integer", 0),
                ("Age", "string", 0),
                ("Containers", "string", 1),
                ("Images", "string", 1),
                ("Selector", "string", 1),
            ],
            vec![
                row("api", "2/2", 2, 1),
                row("checkout", "1/3", 3, 2),
                row("worker", "1/1", 1, 3),
            ],
        );
        listed(&mut kinds, &table, &body);
        kinds.tick(NOW, &engine, &channels);
        let view = channels.kind_view();
        let loaded = view.load();
        assert_eq!(loaded.kind, Some(deployments));
        assert_eq!(loaded.mode, KindMode::Watching);
        assert_eq!(loaded.table.row_count(), 3);
        assert_eq!(loaded.columns[0].name, "Name");
        assert!(loaded.primary_columns < loaded.columns.len());

        // Sort by "Up-to-date" (an integer column), descending.
        let generation = Generation {
            context_gen: loaded.table.context_gen,
            view_gen: loaded.table.view_gen,
        };
        let sort = CommandMessage {
            generation,
            body: Command::SetSort {
                table: TableId::Resources,
                sort: SortSpec {
                    column: SortColumn::Cell(2),
                    direction: SortDirection::Descending,
                },
            },
        };
        // The table publishes at most every `PUBLISH_INTERVAL_MS`.
        let later = NOW + kd_core::table::PUBLISH_INTERVAL_MS;
        assert!(kinds.intercept(&sort, later));
        kinds.tick(later, &engine, &channels);
        let loaded = view.load();
        assert_eq!(loaded.table.sort.column, SortColumn::Cell(2));
        assert_eq!(loaded.table.sort.direction, SortDirection::Descending);
        let names: Vec<&str> = loaded
            .table
            .rows
            .iter()
            .map(|row| row.key.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["checkout", "api", "worker"],
            "most up to date first"
        );

        // The detail of the first row: one GET, then a generic summary of the object.
        let key = loaded
            .table
            .rows
            .first()
            .map(|row| row.key.clone())
            .expect("a row");
        assert!(matches!(key.kind, Kind::Resource(_)));
        while events.try_recv().is_ok() {}
        let command = CommandMessage {
            generation,
            body: Command::OpenDetail { key: key.clone() },
        };
        let to_engine = kinds.engine_command(&command, &engine, later + 1);
        assert_eq!(to_engine.body, Command::CloseDetail, "answered here");
        let actions = kinds.take_actions();
        let [
            KindAction::FetchDetail {
                request,
                kind,
                key: fetched,
            },
        ] = actions.as_slice()
        else {
            panic!("{actions:?}");
        };
        assert_eq!((kind.id, fetched), (deployments, &key));
        let mut object = json!({"apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": key.name, "namespace": key.namespace, "uid": "uid-deployment"},
            "spec": {"replicas": 3, "selector": {"matchLabels": {"app": key.name}}},
            "status": {"replicas": 3, "readyReplicas": 1, "conditions": [
                {"type": "Available", "status": "False", "reason": "MinimumReplicasUnavailable"},
                {"type": "Progressing", "status": "True", "reason": "ReplicaSetUpdated"}]}});
        sanitize_object(&mut object, false);
        kinds.apply(KindInput::Detail {
            request: *request,
            outcome: ObjectOutcome::Found(object),
            events: Vec::new(),
        });
        kinds.tick(later + 2, &engine, &channels);
        let summary = summary_of(&events, &key).expect("the detail of the row");
        assert_eq!(summary.kind_name, "Deployment");
        assert!(!summary.conditions.is_empty(), "{summary:?}");
    }

    #[test]
    fn another_kind_holds_nothing() {
        let (mut kinds, engine, _channels) = host();
        let issuer = ObjectKey {
            kind: Kind::Resource(ResourceId::of(cm::GROUP, "clusterissuers")),
            namespace: None,
            name: "letsencrypt-prod".to_string(),
        };
        kinds.engine_command(&detail(&issuer), &engine, NOW);
        assert!(started(&kinds.take_actions()).is_empty());
    }
}
