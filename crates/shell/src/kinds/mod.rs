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
//!   kind, another list of it or `CloseKind` leaves it running
//!   [`KIND_LINGER_MS`] more, so that coming back is instant; then it stops;
//! - `SetKindNamespace` picks the namespaces of every generic table, kept across
//!   kinds: a kind is listed in every namespace and the namespaces limit its rows in
//!   memory (no new list); only a kind whose list of every namespace is refused (403)
//!   or too big to watch (a snapshot) is listed in each namespace picked alone, while
//!   some are picked: one table per namespace, whose rows the browser shows as one
//!   (a watch change of one of them passes through, the end of a list or a refusal
//!   shows them merged again);
//! - the Namespaces of the cluster are one more table, held while the host runs and
//!   the cluster serves them with `list` (metadata only, listed then watched, like any
//!   table): their names go to [`KindList::namespaces`], the choices of the namespace
//!   token; `None` while that list is refused, failed before its first list, or too
//!   big to be whole (a truncated snapshot);
//! - the rows of every running table are kept (in memory only) for the relations of
//!   the generic detail;
//! - `OpenDetail` of a kind of the generic browser (or of a Secret, ConfigMap or Event
//!   the engine does not hold) is answered here: one GET of the object and its
//!   Events, then `DetailUpdated`; the YAML stays with the detail host. It is read again
//!   when its row changes, and every [`DETAIL_FOLLOW_MS`] while no running table has its
//!   row (a Secret opened over another page, a kind that cannot be listed);
//! - the detail of a cert-manager Certificate also holds the tables of its
//!   CertificateRequests, Orders and Challenges in its namespace (`Table`, metadata
//!   only, listed then watched) while it is open, then [`KIND_LINGER_MS`] more: its
//!   summary carries the issuance chain linked from their rows, and is read again when
//!   the row of the Certificate changes;
//! - the releases of Helm are listed in every namespace too; when that is refused and no
//!   namespace is picked, in the namespaces whose Secrets the app already follows
//!   ([`KindHost::set_followed`]), and the table keeps saying that its view is limited. The
//!   detail of a release is read again when any of its revisions changes; its content never
//!   comes here (`crate::helm_content`), since the assistant reads this host;
//! - answers of a stopped table or of a closed detail are ignored.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::detail::{DetailEvent, DetailSummary, DetailView, EventsRead};
use kd_api::freshness::Freshness;
use kd_api::overview::DeletingObject;
use kd_api::resources::cert_manager::{self as cm, ChainRead, IssuanceChain};
use kd_api::resources::{
    ColumnDef, GenericRow, KIND_LINGER_MS, KindList, KindListCell, KindMode, KindStatus,
    KindViewCell, ResourceId, ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::view::{NamespaceFilter, TableId};
use kd_api::{
    Code, Command, CommandMessage, Envelope, Event, EventMessage, Generation, Kind, ObjectKey,
    UnixMillis,
};
use kd_core::engine::{
    DETAIL_READ_AGAIN_MS, Engine, EngineChannels, EventsAsk, deleted_view, same_content,
};
use kd_core::helm::{is_releases, summary_of};
use kd_core::kinds::RelationContext;
use kd_core::kinds::cert_manager::{ChainRows, issuance_chain};
use kd_core::model::time::parse_rfc3339_millis;
use kd_core::resources::{
    KindBrowser, KindFeed, ObjectEvents, ObjectOutcome, ObjectState, resource_detail_view,
};
use serde_json::Value;

use crate::reach::is_cut;

/// How often what the open detail counts and names of the other objects is looked at again.
const DETAIL_REFRESH_MS: i64 = 500;

/// How often the object of the open detail is read again while no table says when it changes.
const DETAIL_FOLLOW_MS: i64 = 10_000;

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
    /// Read the Events of the object of the detail of the engine; the answer goes to it
    /// (`EngineInput::DetailEvents`).
    FetchEvents(EventsAsk),
    /// Read the content of one revision of a Helm release; the answer goes to the host of
    /// the contents (`crate::helm_content`), never to this one.
    ReadRelease {
        /// Number of the read.
        id: u64,
        /// The release.
        release: ObjectKey,
        /// The revision.
        revision: u32,
    },
    /// Forget the read of a content in flight.
    CancelRelease,
    /// Read again which kinds the cluster serves; answer with [`KindInput::Kinds`].
    ReadKinds(WhyRead),
}

/// Why the kinds of the cluster are read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhyRead {
    /// The app created or deleted an object that defines kinds: the cluster serves them, or
    /// does not any more, a moment later.
    Changed,
    /// The user refreshed a page or a list.
    Refreshed,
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
        /// Its Events; none for an object that was not read.
        events: ObjectEvents,
    },
}

/// The cache of one running table.
#[derive(Debug, Clone)]
struct TableCache {
    columns: Vec<ColumnDef>,
    primary: usize,
    /// The server gives the columns of the kind. Nothing says that it does not before they come.
    table_format: bool,
    mode: Option<KindMode>,
    status: Option<KindStatus>,
    rows: BTreeMap<ObjectKey, GenericRow>,
    /// Rows of a list in progress.
    listing: Option<BTreeMap<ObjectKey, GenericRow>>,
    /// When to stop it, once left.
    stop_at: Option<UnixMillis>,
}

impl Default for TableCache {
    fn default() -> Self {
        TableCache {
            columns: Vec::new(),
            primary: 0,
            table_format: true,
            mode: None,
            status: None,
            rows: BTreeMap::new(),
            listing: None,
            stop_at: None,
        }
    }
}

/// The generic detail open now.
#[derive(Debug, Clone)]
struct OpenDetail {
    key: ObjectKey,
    kind: ResourceKind,
    request: u64,
    object: Option<Result<Value, ()>>,
    /// The cluster does not hold it any more: `object` is what was read of it.
    gone: bool,
    /// The network cut its last read.
    cut: bool,
    events: Vec<DetailEvent>,
    events_read: EventsRead,
    /// The cluster refuses it, or it cannot be read: asking again says the same.
    refused: bool,
    /// When a 403 answered its last read.
    forbidden_at: Option<UnixMillis>,
    /// To build and send, whatever it shows.
    dirty: bool,
    /// An answer came: to build at once, and to send if it changes what shows.
    answered: bool,
    /// A Certificate: the tables of its issuance chain, held while it is open.
    chain: Option<ChainTables>,
    /// The last view sent, `None` before the first one.
    last: Option<DetailView>,
    /// The rows it names, its own one too, each with the table that gave it.
    rows: Vec<(TableRef, GenericRow)>,
    /// The changes of the tables and of the engine that `last` was built on.
    built_on: (u64, u64),
    /// When it was.
    built_at: UnixMillis,
    /// Its row changed since the object was asked for: to read again.
    changed: bool,
    /// The object is asked for, and not answered yet.
    reading: bool,
    /// When it was last asked for, or still waited for.
    read_at: UnixMillis,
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

/// The kind of the Namespaces of the cluster, the source of the choices of the
/// namespace token.
fn namespaces_kind() -> ResourceId {
    ResourceId::of("", "namespaces")
}

/// The generic browser of one host.
#[derive(Debug)]
pub(crate) struct KindHost {
    list: KindListCell,
    view: KindViewCell,
    kinds: KindList,
    browser: KindBrowser,
    /// The tables the browser shows now: none, the table of the open kind, or one
    /// table per namespace picked (a kind of [`KindHost::narrow`]).
    open: Vec<TableRef>,
    /// The table of the Namespaces of the cluster, held while the host runs.
    namespace_source: Option<TableRef>,
    caches: BTreeMap<TableRef, TableCache>,
    detail: Option<OpenDetail>,
    last_request: u64,
    kinds_changed: bool,
    connected: bool,
    /// Whether a watch reaches the cluster ([`KindHost::set_reached`]).
    reached: bool,
    pending: Vec<KindAction>,
    /// Increases each time the rows of a table change or a table stops (the command
    /// palette builds its index again then).
    revision: u64,
    /// The kinds whose list of every namespace cannot serve the namespaces picked:
    /// refused (403 on `list`) or too big to watch (a snapshot). With namespaces
    /// picked, each of them is listed alone ([`KindHost::tables_for`]).
    narrow: BTreeSet<ResourceId>,
    /// The Helm release open in the detail changed since the last
    /// [`KindHost::take_release_changed`].
    release_changed: bool,
    /// What the last read of the open detail changed, that no row said
    /// ([`KindHost::take_object_news`]).
    object_news: Option<KindFeed>,
    /// The namespaces whose Secrets the app follows.
    followed: BTreeSet<String>,
    /// Listing the releases of every namespace was refused.
    releases_refused: bool,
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
        | Command::CheckRows { table, .. }
        | Command::Reorder { table } => *table == TableId::Resources,
        _ => false,
    }
}

impl KindHost {
    /// The generic browser of the host of `channels`, with the kinds known before
    /// discovery (`connected`: the source can read the cluster now).
    pub(crate) fn new(channels: &EngineChannels, kinds: KindList, connected: bool) -> Self {
        let mut host = KindHost {
            list: channels.kind_list(),
            view: channels.kind_view(),
            kinds,
            browser: KindBrowser::new(),
            open: Vec::new(),
            namespace_source: None,
            caches: BTreeMap::new(),
            detail: None,
            last_request: 0,
            kinds_changed: true,
            connected,
            reached: true,
            pending: Vec::new(),
            revision: 0,
            narrow: BTreeSet::new(),
            release_changed: false,
            object_news: None,
            followed: BTreeSet::new(),
            releases_refused: false,
        };
        host.list.publish(host.kinds.clone());
        host.hold_namespace_source();
        host
    }

    /// Holds the table of the Namespaces of the cluster once the kind list serves them
    /// with `list` (it never stops while the host runs).
    fn hold_namespace_source(&mut self) {
        if self.namespace_source.is_some() {
            return;
        }
        let Some(kind) = self
            .kinds
            .get(namespaces_kind())
            .filter(|kind| kind.can_list && !kind.namespaced)
        else {
            return;
        };
        let table = TableRef {
            kind: kind.id,
            namespace: None,
        };
        self.hold(&table);
        self.namespace_source = Some(table);
    }

    /// Whether `table` is the one of the Namespaces of the cluster.
    pub(crate) fn is_namespace_table(&self, table: &TableRef) -> bool {
        self.namespace_source.as_ref() == Some(table)
    }

    /// The Namespaces of the cluster that are being deleted, by name (none while they
    /// cannot be read).
    pub(crate) fn deleting_namespaces(&self) -> Vec<DeletingObject> {
        let held = self.namespace_source.as_ref();
        let Some(cache) = held.and_then(|table| self.caches.get(table)) else {
            return Vec::new();
        };
        let rows = cache.rows.values().filter(|row| !row.deleted);
        rows.filter_map(|row| {
            let key = row.key.clone();
            row.deleting_at.map(|at| DeletingObject { key, at })
        })
        .collect()
    }

    /// Publishes the names of the Namespaces of the cluster when they changed
    /// ([`KindList::namespaces`]).
    fn note_namespaces(&mut self) {
        let names = self
            .namespace_source
            .as_ref()
            .and_then(|table| self.caches.get(table))
            .and_then(namespace_names);
        if names != self.kinds.namespaces {
            self.kinds.namespaces = names;
            self.kinds_changed = true;
            self.list.publish(self.kinds.clone());
        }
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

    /// The rows checked in the open table for a group action: in the order of the list,
    /// then the hidden ones by key.
    pub(crate) fn checked(&self) -> Vec<ObjectKey> {
        self.browser.checked()
    }

    /// Hands over the CPU and memory of the Nodes after a reading of metrics-server.
    pub(crate) fn set_node_meters(&mut self, meters: Vec<(String, kd_api::usage::Meters)>) {
        self.browser.set_node_meters(meters);
    }

    /// Hands over how full the volumes of the claims are, for the list on screen: the rows of
    /// [`KindHost::held_rows`], which the assistant reads, never hold them.
    pub(crate) fn set_volumes(&mut self, volumes: kd_core::resources::VolumesSeen) {
        self.browser.set_volumes(volumes);
    }

    /// Unchecks these rows of the open table: their group action was accepted.
    pub(crate) fn uncheck(&mut self, keys: &[ObjectKey]) {
        self.browser.uncheck(keys);
    }

    /// Whether a table watched now lists every object of the kind and the namespace of `key`: when
    /// [`KindHost::held_rows`] does not have it, it does not exist.
    pub(crate) fn watches(&self, key: &ObjectKey) -> bool {
        self.caches.iter().any(|(table, cache)| {
            Kind::Resource(table.kind) == key.kind
                && (table.namespace.is_none() || table.namespace == key.namespace)
                && cache.mode == Some(KindMode::Watching)
                && cache.status == Some(KindStatus::Ok)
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
            Some(Ok(object)) if !detail.gone => Some(object),
            _ => None,
        }
    }

    /// The Events of the generic detail open now, when it is `key`.
    pub(crate) fn detail_events(&self, key: &ObjectKey) -> &[DetailEvent] {
        let detail = self.detail.as_ref().filter(|detail| &detail.key == key);
        detail.map_or(&[], |detail| &detail.events)
    }

    /// Takes the actions queued for the source.
    pub(crate) fn take_actions(&mut self) -> Vec<KindAction> {
        std::mem::take(&mut self.pending)
    }

    /// The network is back, or may be: the object of the open detail is read again when the
    /// network cut its read.
    pub(crate) fn read_cut_again(&mut self) {
        if let Some(detail) = &mut self.detail
            && !detail.reading
        {
            detail.changed |= std::mem::take(&mut detail.cut);
        }
    }

    /// Whether a watch reaches the cluster: while none does, the app is offline.
    pub(crate) fn set_reached(&mut self, reached: bool) {
        self.reached = reached;
    }

    /// The source can read the cluster again (`true`, every running table starts
    /// again) or not any more (`false`, the open table says "hors ligne").
    pub(crate) fn set_connected(&mut self, connected: bool) {
        if connected == self.connected {
            return;
        }
        self.connected = connected;
        if connected {
            // Another session: the rights may have changed.
            self.releases_refused = false;
            for table in self.caches.keys().cloned().collect::<Vec<_>>() {
                if let Some(kind) = self.kinds.get(table.kind).cloned() {
                    self.pending.push(KindAction::Start { table, kind });
                }
            }
            if let Some(detail) = &mut self.detail {
                detail.reading = true;
                self.pending.push(KindAction::FetchDetail {
                    request: detail.request,
                    kind: detail.kind.clone(),
                    key: detail.key.clone(),
                });
            }
            // The held tables of a chain have a cache: started again above.
        } else if !self.open.is_empty() {
            self.browser.apply(KindFeed::Status(KindStatus::Offline));
        }
    }

    /// Another user signed in: the rows and the object of the open detail were read with the
    /// rights of the one before. The tables stay, and the next session reads all of it again.
    pub(crate) fn forget_rows(&mut self) {
        for cache in self.caches.values_mut() {
            cache.rows.clear();
            cache.listing = None;
            cache.mode = None;
            cache.status = None;
        }
        self.revision += 1;
        if let Some(detail) = &mut self.detail {
            (detail.object, detail.gone) = (None, false);
            (detail.refused, detail.forbidden_at) = (false, None);
            (detail.events, detail.events_read) = (Vec::new(), EventsRead::NotYet);
            (detail.last, detail.rows) = (None, Vec::new());
            detail.dirty = true;
        }
        // An empty list that is still read.
        self.browser.apply(KindFeed::ListStarted);
        self.browser.apply(KindFeed::ListDone {
            mode: KindMode::Loading { received: 0 },
        });
        if !self.connected {
            self.browser.apply(KindFeed::Status(KindStatus::Offline));
        }
    }

    /// Whether `release` is the one open in the detail and its history holds `revision`.
    pub(crate) fn shows_revision(&self, release: &ObjectKey, revision: u32) -> bool {
        kd_api::helm::is_release(release.kind)
            && self
                .detail_object(release)
                .and_then(summary_of)
                .is_some_and(|summary| summary.holds(revision))
    }

    /// Whether the release open in the detail changed since the last call: its content is
    /// no longer the one shown.
    pub(crate) fn take_release_changed(&mut self) -> bool {
        std::mem::take(&mut self.release_changed)
    }

    /// What the last read of the open detail changed when no table has its row: the news that
    /// a row would have brought, for those who follow the rows.
    pub(crate) fn take_object_news(&mut self) -> Option<KindFeed> {
        self.object_news.take()
    }

    /// The namespaces whose Secrets the app follows now: where the releases are listed
    /// when their list of every namespace is refused.
    pub(crate) fn set_followed(&mut self, namespaces: BTreeSet<String>) {
        self.followed = namespaces;
    }

    /// Whether the open table lists the releases of the namespaces followed, for want of
    /// every namespace.
    fn limited(&self) -> bool {
        self.releases_refused
            && self.browser.namespace().is_all()
            && self.browser.kind().is_some_and(is_releases)
            && self.open.iter().any(|table| table.namespace.is_some())
    }

    /// A limited list says so, unless one of its tables has something else to say.
    fn say_limited(&mut self) {
        let fine = self.open.iter().all(|table| {
            self.caches
                .get(table)
                .is_none_or(|cache| matches!(cache.status, None | Some(KindStatus::Ok)))
        });
        if fine && self.limited() {
            self.browser.apply(KindFeed::Status(KindStatus::Forbidden {
                verb: "list".to_string(),
            }));
        }
    }

    /// Handles a command of the generic browser ([`is_kind_command`]).
    pub(crate) fn handle(&mut self, message: &CommandMessage, now: UnixMillis) {
        match &message.body {
            // The namespace picked stays: the new kind shows its rows in it.
            Command::OpenKind { kind } => self.open_table(*kind, now),
            Command::CloseKind => {
                self.leave_open(now);
                self.browser.close();
            }
            // Kept for the kinds opened next, even with none open now.
            Command::SetKindNamespace { namespace } => {
                self.browser.set_namespace(namespace.clone());
                if let Some(open) = self.open.first().map(|table| table.kind) {
                    self.open_table(open, now);
                }
            }
            Command::Refresh => {
                for table in self.open.clone() {
                    self.pending.push(KindAction::Refresh { table });
                }
            }
            _ => {
                self.browser.handle_command(message);
            }
        }
    }

    /// The tables that list `kind` now: every namespace, or each namespace picked
    /// alone for a kind of [`KindHost::narrow`]. The releases refused in every namespace
    /// are listed in each namespace followed while none is picked.
    fn tables_for(&self, kind: &ResourceKind) -> Vec<TableRef> {
        let picked = self.browser.namespace();
        if self.releases_refused
            && picked.is_all()
            && is_releases(kind)
            && !self.followed.is_empty()
        {
            return self
                .followed
                .iter()
                .map(|namespace| TableRef {
                    kind: kind.id,
                    namespace: Some(namespace.clone()),
                })
                .collect();
        }
        if kind.namespaced && self.narrow.contains(&kind.id) && !picked.is_all() {
            return picked
                .iter()
                .map(|namespace| TableRef {
                    kind: kind.id,
                    namespace: Some(namespace.to_string()),
                })
                .collect();
        }
        vec![TableRef {
            kind: kind.id,
            namespace: None,
        }]
    }

    /// Shows `kind` in the browser, from the tables that list it now
    /// ([`KindHost::tables_for`]); the tables shown before linger.
    fn open_table(&mut self, kind: ResourceId, now: UnixMillis) {
        let Some(resource) = self.kinds.get(kind).cloned() else {
            return;
        };
        let tables = self.tables_for(&resource);
        if self.open == tables {
            return;
        }
        self.leave_open(now);
        let scope =
            NamespaceFilter::from_names(tables.iter().filter_map(|table| table.namespace.clone()));
        self.browser.open(resource.clone(), scope);
        let mut running = false;
        for table in &tables {
            match self.caches.get_mut(table) {
                Some(cache) => {
                    // Still running: what it holds shows at once.
                    cache.stop_at = None;
                    running = true;
                }
                None => {
                    self.caches.insert(table.clone(), TableCache::default());
                    if self.connected {
                        self.pending.push(KindAction::Start {
                            table: table.clone(),
                            kind: resource.clone(),
                        });
                    }
                }
            }
        }
        self.open = tables;
        if running {
            self.show_open();
        }
        // After what the tables hold: their status is the one of before the cut.
        if !self.connected {
            self.browser.apply(KindFeed::Status(KindStatus::Offline));
        }
    }

    /// Shows what the open tables hold in the browser: one table as it is, several as
    /// one ([`merged_cache`]).
    fn show_open(&mut self) {
        let cache = match self.open.as_slice() {
            [] => return,
            [table] => match self.caches.get(table) {
                Some(cache) => cache.clone(),
                None => return,
            },
            tables => merged_cache(tables.iter().filter_map(|table| self.caches.get(table))),
        };
        replay_into(&mut self.browser, &cache);
        self.say_limited();
    }

    fn leave_open(&mut self, now: UnixMillis) {
        for table in std::mem::take(&mut self.open) {
            if let Some(cache) = self.caches.get_mut(&table) {
                cache.stop_at = Some(now + KIND_LINGER_MS);
            }
        }
    }

    /// Whether the detail of `key` is answered here, not by the engine: a kind of the
    /// generic browser, an Event of a generic table, a Secret, a ConfigMap or an ESO
    /// object of a generic table that the engine does not hold, or a Secret or a ConfigMap of
    /// a namespace where it does not follow them. The object open here stays answered here.
    pub(crate) fn answers_detail(&self, key: &ObjectKey, engine: &Engine) -> bool {
        if self.detail.as_ref().is_some_and(|open| open.key == *key) {
            return true;
        }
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
                let namespace = key.namespace.as_deref();
                let is_unknown = matches!(key.kind, Kind::Secret | Kind::ConfigMap)
                    && matches!(
                        engine.state().freshness_for(key.kind, namespace),
                        Freshness::Untracked | Freshness::Forbidden { .. }
                    );
                !engine.state().contains(key)
                    && (is_unknown
                        || (self.caches.values()).any(|cache| cache.rows.contains_key(key)))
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
                // Asked for again: what could not be read is.
                detail.changed |= matches!(detail.events_read, EventsRead::Failed { .. });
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
            gone: false,
            cut: false,
            refused: false,
            forbidden_at: None,
            events: Vec::new(),
            events_read: EventsRead::NotYet,
            dirty: true,
            answered: false,
            chain,
            last: None,
            rows: Vec::new(),
            built_on: (0, 0),
            built_at: now,
            changed: false,
            reading: self.connected,
            read_at: now,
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
            if keep.is_some_and(|keep| keep.holds(table)) || self.open.contains(table) {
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
            KindInput::Kinds(mut list) => {
                // Discovery knows the kinds; the names of the Namespaces stay.
                list.namespaces = self.kinds.namespaces.clone();
                if list != self.kinds {
                    self.kinds = list;
                    self.kinds_changed = true;
                    self.list.publish(self.kinds.clone());
                }
                self.hold_namespace_source();
            }
            KindInput::Feed { table, feed } => self.apply_feed(table, feed),
            KindInput::Detail {
                request,
                outcome,
                events,
            } => {
                let is_followed = self.has_live_row();
                let Some(detail) = &mut self.detail else {
                    return;
                };
                if detail.request != request {
                    return;
                }
                detail.reading = false;
                detail.cut = matches!(outcome, ObjectOutcome::Failed(code, _) if is_cut(code));
                detail.refused = matches!(
                    outcome,
                    ObjectOutcome::Forbidden(_) | ObjectOutcome::Failed(Code::DetailTooLarge, _)
                );
                detail.forbidden_at = matches!(outcome, ObjectOutcome::Forbidden(_))
                    .then(|| detail.forbidden_at.unwrap_or(detail.read_at));
                let is_found = matches!(outcome, ObjectOutcome::Found(_));
                match outcome {
                    ObjectOutcome::Found(object) => {
                        let is_other = matches!(&detail.object, Some(Ok(read)) if *read != object);
                        if is_other && !is_followed {
                            self.release_changed |= is_releases(&detail.kind);
                            let row = Box::new(row_of(&detail.key, &object));
                            self.object_news = Some(KindFeed::Upsert(row));
                        }
                        (detail.object, detail.gone) = (Some(Ok(object)), false);
                        detail.events_read = events.state();
                        // A read that failed keeps those known.
                        if events.failed.is_none() || detail.events.is_empty() {
                            detail.events = events.views();
                        }
                    }
                    ObjectOutcome::Absent if matches!(detail.object, Some(Ok(_))) => {
                        if !detail.gone && !is_followed {
                            self.object_news = Some(KindFeed::Delete(detail.key.clone()));
                        }
                        detail.gone = true;
                    }
                    ObjectOutcome::Absent => {
                        detail.object = Some(Err(()));
                        (detail.events, detail.events_read) = (Vec::new(), EventsRead::NotYet);
                    }
                    // A refused or failed read keeps what was shown: the table row on a
                    // first read, the last object read on a later one.
                    ObjectOutcome::Forbidden(_) => {}
                    ObjectOutcome::Failed(code, _) => {
                        detail.events_read = EventsRead::Failed { code };
                    }
                }
                detail.answered = true;
                // Any other answer leaves the older object: asking at once would not end.
                if is_found {
                    self.compare_with_rows();
                }
            }
        }
    }

    /// The object of the open detail and the list of its kind are often asked for together:
    /// when the list is the newer one, its row does not say again what changed in between.
    fn compare_with_rows(&mut self) {
        let is_behind = self.is_behind_its_row();
        if let Some(detail) = &mut self.detail {
            detail.changed |= is_behind;
        }
    }

    /// Whether what was read of the object of the open detail is older than its row.
    fn is_behind_its_row(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            let Some(Ok(object)) = &detail.object else {
                return false;
            };
            (self.caches.values())
                .filter_map(|cache| cache.rows.get(&detail.key))
                .any(|row| is_older(object, row))
        })
    }

    /// Whether a row says when the object of the open detail changes: the one it has in a
    /// table that the cluster keeps up to date.
    fn has_live_row(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            self.caches.values().any(|cache| {
                cache.mode == Some(KindMode::Watching)
                    && cache.status == Some(KindStatus::Ok)
                    && cache.rows.contains_key(&detail.key)
            })
        })
    }

    fn apply_feed(&mut self, table: TableRef, feed: KindFeed) {
        let Some(cache) = self.caches.get_mut(&table) else {
            // A table stopped meanwhile.
            return;
        };
        // The version of the object open in the detail, before and after.
        let open_object = self
            .detail
            .as_ref()
            .filter(|detail| detail.kind.id == table.kind)
            .map(|detail| detail.key.clone());
        let row_version = |cache: &TableCache| {
            open_object
                .as_ref()
                .and_then(|key| cache.rows.get(key))
                .map(|row| row.resource_version.clone())
        };
        let row_before = row_version(cache);
        let first_list = cache.mode.is_none();
        let first_rows = first_list && matches!(feed, KindFeed::ListDone { .. });
        // The version of the release open in the detail, before and after.
        let open_release = self
            .detail
            .as_ref()
            .filter(|detail| detail.kind.id == table.kind && is_releases(&detail.kind))
            .map(|detail| detail.key.clone());
        let version = |cache: &TableCache| {
            open_release
                .as_ref()
                .and_then(|release| cache.rows.get(release))
                .and_then(|row| row.resource_version.clone())
        };
        let before = version(cache);
        update_cache(cache, &feed);
        // The first list of a table is no news of the release: its detail was just read.
        let first_seen = before.is_none() && matches!(feed, KindFeed::ListDone { .. });
        let release_changed = version(cache) != before && !first_seen;
        let row_changed = row_version(cache) != row_before && !first_list;
        self.revision += 1;
        // Whether the list of every namespace can serve one namespace (the next tick
        // moves the open kind to the table it needs).
        if table.namespace.is_none() {
            match &feed {
                KindFeed::Status(KindStatus::Forbidden { verb }) if verb == "list" => {
                    self.narrow.insert(table.kind);
                    self.releases_refused |= table.kind == kd_api::helm::releases();
                }
                KindFeed::ListDone {
                    mode: KindMode::Snapshot { .. },
                } => {
                    self.narrow.insert(table.kind);
                }
                KindFeed::ListDone {
                    mode: KindMode::Watching,
                } => {
                    self.narrow.remove(&table.kind);
                }
                _ => {}
            }
        }
        if let Some(detail) = &mut self.detail {
            let own_row = matches!(&feed, KindFeed::Upsert(row) if row.key == detail.key);
            let chain = detail.chain.as_ref();
            if own_row || chain.is_some_and(|chain| chain.holds(&table)) {
                detail.dirty = true;
            }
            // A Certificate changed: read it again, so that its summary agrees with the
            // chain (watched); the last object stays shown meanwhile. A release: its
            // history is read again, and its content goes.
            self.release_changed |= release_changed;
            if (release_changed || own_row && chain.is_some()) && self.connected {
                self.last_request += 1;
                detail.request = self.last_request;
                detail.reading = true;
                self.pending.push(KindAction::FetchDetail {
                    request: detail.request,
                    kind: detail.kind.clone(),
                    key: detail.key.clone(),
                });
            } else if row_changed {
                // Any other object: read again by the next tick that can.
                detail.changed = true;
            }
        }
        if first_rows {
            self.compare_with_rows();
        }
        if self.namespace_source.as_ref() == Some(&table) {
            self.note_namespaces();
        }
        if !self.open.contains(&table) {
            return;
        }
        if self.open.len() == 1 {
            let settles = matches!(feed, KindFeed::ListDone { .. } | KindFeed::Status(_));
            self.browser.apply(feed);
            if settles {
                self.say_limited();
            }
            return;
        }
        // One table of several (one per namespace picked): a watch change passes
        // through (the namespaces do not overlap); the rows of a list show with those
        // of the others once it ends.
        match feed {
            KindFeed::Upsert(_) | KindFeed::Delete(_) | KindFeed::Columns { .. } => {
                self.browser.apply(feed);
            }
            KindFeed::ListStarted | KindFeed::Rows(_) => {}
            KindFeed::ListDone { .. } | KindFeed::Status(_) => self.show_open(),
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
        // The open kind moves to the tables it needs now: its list of every namespace
        // was refused or turned out too big while namespaces are picked (or the
        // reverse).
        if let Some(open) = self.open.first().map(|table| table.kind) {
            let wanted = self
                .kinds
                .get(open)
                .map(|resource| self.tables_for(resource));
            if wanted.is_some_and(|wanted| wanted != self.open) {
                self.open_table(open, now);
            }
        }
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
                    && self.namespace_source.as_ref() != Some(*table)
            })
            .map(|(table, _)| table.clone())
            .collect();
        for table in expired {
            self.caches.remove(&table);
            self.revision += 1;
            self.pending.push(KindAction::Stop { table });
        }
        self.read_detail_again(now);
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

    /// Reads the object of the open detail again once its row changed, not more often than
    /// [`DETAIL_READ_AGAIN_MS`]; without a row that says so, or when its read failed, every
    /// [`DETAIL_FOLLOW_MS`]. One read at a time. What was read stays shown meanwhile.
    fn read_detail_again(&mut self, now: UnixMillis) {
        let is_followed = self.has_live_row() && !self.is_behind_its_row();
        let Some(detail) = &mut self.detail else {
            return;
        };
        if detail.reading {
            detail.read_at = now;
            return;
        }
        // A clock that went back waits for nothing.
        let read_at = detail.read_at;
        let has_waited = |wait: i64| !(read_at..read_at + wait).contains(&now);
        let is_over = detail.gone || detail.refused || matches!(detail.object, Some(Err(())));
        // What the network cut is asked for again at its own pace (`read_cut_again`).
        let is_wanted = !is_followed || detail.object.is_none();
        let is_blind = is_wanted && !is_over && !detail.cut && self.reached;
        let is_due = detail.changed && has_waited(DETAIL_READ_AGAIN_MS)
            || is_blind && has_waited(DETAIL_FOLLOW_MS);
        if !is_due || !self.connected {
            return;
        }
        self.last_request += 1;
        detail.request = self.last_request;
        (detail.changed, detail.reading, detail.read_at) = (false, true, now);
        self.pending.push(KindAction::FetchDetail {
            request: detail.request,
            kind: detail.kind.clone(),
            key: detail.key.clone(),
        });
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
        let basis = (self.revision, engine.state_revision());
        let asked = std::mem::take(&mut detail.dirty);
        if !std::mem::take(&mut detail.answered) && !asked {
            // A clock that went back waits for nothing.
            let too_soon = (detail.built_at..detail.built_at + DETAIL_REFRESH_MS).contains(&now);
            let is_over = detail.gone || matches!(detail.object, Some(Err(())));
            // Its row went from a list that runs: the read that follows says whether the object
            // did.
            let is_leaving = (detail.changed || detail.reading)
                && (self.caches.iter())
                    .any(|(table, cache)| lists(table, cache, detail.kind.id, &detail.key))
                && !(self.caches.values()).any(|cache| cache.rows.contains_key(&detail.key));
            if basis == detail.built_on || too_soon || is_over || is_leaving {
                return false;
            }
        }
        (detail.built_on, detail.built_at) = (basis, now);
        let last = detail.last.take();
        let mut view = match &last {
            Some(last) if detail.gone => last.clone(),
            _ => build_detail(detail, engine, &self.kinds, &self.caches, now),
        };
        if detail.gone {
            view = deleted_view(&view, now);
        }
        let is_news = asked || last.is_none_or(|last| !same_content(&last, &view));
        detail.last = Some(view.clone());
        is_news
            && send(
                channels,
                engine.generation(),
                Event::DetailUpdated {
                    detail: Box::new(view),
                },
            )
    }
}

/// The row of an object that was read alone, without a cell: which one it is, and how far it
/// has changed.
fn row_of(key: &ObjectKey, object: &Value) -> GenericRow {
    let text = |path: &str| object.pointer(path).and_then(Value::as_str);
    GenericRow {
        key: key.clone(),
        uid: text("/metadata/uid").map(str::to_string),
        resource_version: text("/metadata/resourceVersion").map(str::to_string),
        cells: Vec::new(),
        primary_cells: 0,
        created_at: None,
        deleting_at: text("/metadata/deletionTimestamp")
            .and_then(|time| parse_rfc3339_millis(time).ok()),
        severity: Severity::Unknown,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        meters: Default::default(),
        volume: None,
        deleted: false,
    }
}

/// Whether `table` lists the objects of `kind` in the namespace of `key`.
fn lists(table: &TableRef, cache: &TableCache, kind: ResourceId, key: &ObjectKey) -> bool {
    table.kind == kind
        && cache.mode.is_some()
        && (table.namespace.is_none() || table.namespace == key.namespace)
}

/// Whether `object` was read before what `row` says of it. A version that is not a number (the
/// one of a Helm release) says nothing.
fn is_older(object: &Value, row: &GenericRow) -> bool {
    let number = |version: Option<&str>| version.and_then(|version| version.parse::<u64>().ok());
    let read = object.pointer("/metadata/resourceVersion");
    number(read.and_then(Value::as_str))
        .zip(number(row.resource_version.as_deref()))
        .is_some_and(|(read, listed)| read < listed)
}

/// The view of the open `detail`, from what was read of its object, the rows of the tables and
/// the state of the engine. Keeps the rows it names.
fn build_detail(
    detail: &mut OpenDetail,
    engine: &Engine,
    kinds: &KindList,
    caches: &BTreeMap<TableRef, TableCache>,
    now: UnixMillis,
) -> DetailView {
    // A row can sit in two tables (all namespaces, and one namespace held by a
    // chain): once.
    let mut seen = BTreeSet::new();
    let (mut tables, mut rows): (Vec<TableRef>, Vec<GenericRow>) = caches
        .iter()
        .flat_map(|(table, cache)| cache.rows.values().map(move |row| (table, row)))
        .filter(|(_, row)| seen.insert(row.key.clone()))
        .map(|(table, row)| (table.clone(), row.clone()))
        .unzip();
    // A table that stopped says nothing more: what it last said of the object stays, until
    // another list of the same kind says otherwise.
    for (table, row) in std::mem::take(&mut detail.rows) {
        let is_followed =
            (caches.iter()).any(|(other, cache)| lists(other, cache, table.kind, &row.key));
        if !is_followed && seen.insert(row.key.clone()) {
            tables.push(table);
            rows.push(row);
        }
    }
    let context = RelationContext {
        state: engine.state(),
        pods: engine.pod_index(),
        kinds,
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
    view.events_read = detail.events_read;
    if let Some(at) = detail.forbidden_at {
        view.header.freshness = Freshness::Forbidden { at };
    }
    if let DetailSummary::Resource(summary) = &mut view.summary {
        if let Some(chain) = &detail.chain {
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
                summary.issuance = Some(Box::new(issuance_of(chain, &uid, caches)));
            }
        }
        let named: BTreeSet<&ObjectKey> = (summary.relations.iter())
            .filter_map(|related| related.key.as_ref())
            .chain([&detail.key])
            .collect();
        detail.rows = (tables.into_iter().zip(rows))
            .filter(|(_, row)| named.contains(&row.key))
            .collect();
    }
    view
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
            cache.rows.insert(row.key.clone(), row.as_ref().clone());
        }
        KindFeed::Delete(key) => {
            cache.rows.remove(key);
        }
        KindFeed::Status(status) => cache.status = Some(status.clone()),
    }
}

/// The names of the Namespaces of the cluster in the cache of their table, sorted:
/// `None` while it is refused, before its first list, or when it is a truncated
/// snapshot (not every namespace).
fn namespace_names(cache: &TableCache) -> Option<Vec<String>> {
    if matches!(cache.status, Some(KindStatus::Forbidden { .. })) {
        return None;
    }
    match cache.mode {
        Some(KindMode::Watching)
        | Some(KindMode::Snapshot {
            truncated: false, ..
        }) => {}
        _ => return None,
    }
    // Cluster-scoped keys of one kind: in name order.
    Some(
        cache
            .rows
            .values()
            .filter(|row| !row.deleted && row.key.namespace.is_none())
            .map(|row| row.key.name.clone())
            .collect(),
    )
}

/// Several tables of one kind (one per namespace picked) as one: their rows, the
/// columns of the first that has some, the first refusal or failure, and a mode once
/// each of them is listed (a snapshot when one is).
fn merged_cache<'a>(caches: impl Iterator<Item = &'a TableCache>) -> TableCache {
    let mut merged = TableCache::default();
    let mut modes = Some(KindMode::Watching);
    let mut status: Option<KindStatus> = None;
    let mut columns_set = false;
    for cache in caches {
        if !columns_set && !cache.columns.is_empty() {
            merged.columns = cache.columns.clone();
            merged.primary = cache.primary;
            merged.table_format = cache.table_format;
            columns_set = true;
        }
        merged.rows.extend(
            cache
                .rows
                .iter()
                .map(|(key, row)| (key.clone(), row.clone())),
        );
        modes = match (modes, &cache.mode) {
            (Some(snapshot @ KindMode::Snapshot { .. }), Some(_)) => Some(snapshot),
            (Some(_), Some(mode)) => Some(mode.clone()),
            (None, _) | (_, None) => None,
        };
        if let (Some(KindStatus::Ok) | None, Some(next)) = (&status, &cache.status) {
            status = Some(next.clone());
        }
    }
    merged.mode = modes;
    merged.status = status;
    merged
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
    use kd_api::detail::DetailPresence;
    use kd_api::view::{SortColumn, SortDirection, SortSpec};
    use kd_core::discovery::{DiscoveredResource, build_kind_list};
    use kd_core::engine::{ApplyOutcome, EngineConfig};
    use kd_core::kinds::builtin_kinds;
    use kd_core::model::time::format_rfc3339;
    use kd_core::model::{EventCompact, Sym};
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
        let mut kinds = KindHost::new(&channels, discovered_kinds(), true);
        // The Namespaces of the cluster are held from the start (the choices of the
        // namespace token).
        assert_eq!(started(&kinds.take_actions()), [namespaces_table()]);
        (kinds, engine, channels)
    }

    /// The table of the Namespaces of the cluster.
    fn namespaces_table() -> TableRef {
        TableRef {
            kind: namespaces_kind(),
            namespace: None,
        }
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
            events: ObjectEvents::default(),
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
            events: ObjectEvents::default(),
        });
        kinds.tick(later + 2, &engine, &channels);
        let summary = summary_of(&events, &key).expect("the detail of the row");
        assert_eq!(summary.kind_name, "Deployment");
        assert!(!summary.conditions.is_empty(), "{summary:?}");

        // Its Events cannot be read: the detail says why, and keeps those it knew.
        let object = json!({"metadata": {"name": key.name, "uid": "uid-deployment"}});
        let event = EventCompact {
            reason: Some(Sym::new("ScalingReplicaSet")),
            ..EventCompact::default()
        };
        let mut read = |events_now: Vec<EventCompact>, failed: Option<Code>| {
            kinds.apply(KindInput::Detail {
                request: *request,
                outcome: ObjectOutcome::Found(object.clone()),
                events: ObjectEvents {
                    events: events_now,
                    failed,
                },
            });
            kinds.tick(later + 3, &engine, &channels);
            let shown = events.try_iter().find_map(|message| match message.body {
                Event::DetailUpdated { detail } => Some((detail.events.len(), detail.events_read)),
                _ => None,
            });
            shown.expect("a view")
        };
        let failed = |code| EventsRead::Failed { code };
        for (events_now, why, shown) in [
            (
                Vec::new(),
                Some(Code::ReadFailed),
                (0, failed(Code::ReadFailed)),
            ),
            (vec![event], None, (1, EventsRead::Done)),
            (
                Vec::new(),
                Some(Code::RbacForbidden),
                (1, failed(Code::RbacForbidden)),
            ),
            (Vec::new(), None, (0, EventsRead::Done)),
        ] {
            assert_eq!(read(events_now, why), shown);
        }
    }

    /// A Pod as its watch says it.
    fn pod_says(engine: &mut Engine, name: &str, app: &str, ready: bool) {
        let owner = json!({"apiVersion": "apps/v1", "kind": "ReplicaSet", "name": "web-1",
            "uid": "00000000-0000-4000-8000-0000000000a1", "controller": true});
        let delta = json!({
            "seq": 1, "at_ms": NOW, "kind": "Pod", "namespace": null, "op": "applied",
            "object": {"kind": "Pod", "apiVersion": "v1",
                "metadata": {"name": name, "namespace": "shop", "resourceVersion": "1",
                    "uid": "00000000-0000-4000-8000-0000000000b1",
                    "labels": {"app": app, "pod-template-hash": "1"}, "ownerReferences": [owner]},
                "spec": {"containers": [{"name": "app", "image": "nginx"}]},
                "status": {"phase": "Running", "conditions": [
                    {"type": "Ready", "status": if ready { "True" } else { "False" }}]}},
        });
        let delta = serde_json::from_value(delta).expect("a delta");
        assert_eq!(engine.apply_delta(&delta, NOW), ApplyOutcome::Upserted);
    }

    /// Opens `key`; answers its request with `object`, when it was read.
    fn opened(kinds: &mut KindHost, engine: &Engine, key: &ObjectKey, object: Option<Value>) {
        kinds.engine_command(&detail(key), engine, NOW);
        assert!(fetch_request(&kinds.take_actions()).is_some());
        if let Some(object) = object {
            answers(kinds, ObjectOutcome::Found(object));
        }
    }

    fn answers(kinds: &mut KindHost, outcome: ObjectOutcome) {
        kinds.apply(KindInput::Detail {
            request: kinds.last_request,
            outcome,
            events: ObjectEvents::default(),
        });
    }

    /// The details sent on `events`.
    fn details(events: &crossbeam_channel::Receiver<EventMessage>) -> Vec<DetailView> {
        (events.try_iter())
            .filter_map(|message| match message.body {
                Event::DetailUpdated { detail } => Some(*detail),
                _ => None,
            })
            .collect()
    }

    fn resource(view: &DetailView) -> &kd_api::resources::ResourceSummary {
        match &view.summary {
            DetailSummary::Resource(summary) => summary,
            other => panic!("not generic: {other:?}"),
        }
    }

    fn service() -> (ObjectKey, Value) {
        let key = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("", "services")),
            "shop",
            "web",
        );
        let object = json!({"apiVersion": "v1", "kind": "Service",
            "metadata": {"name": "web", "namespace": "shop", "uid": "uid-service"},
            "spec": {"selector": {"app": "web"}, "ports": [{"port": 80}]}});
        (key, object)
    }

    /// Its Pods get ready one after another, and the Service itself does not move.
    #[test]
    fn an_open_object_follows_the_others_it_counts() {
        let (mut kinds, mut engine, channels) = host();
        let events = channels.ui_handles().events;
        for (pod, ready) in [("web-a", true), ("web-b", false), ("web-c", false)] {
            pod_says(&mut engine, pod, "web", ready);
        }
        let (key, object) = service();
        opened(&mut kinds, &engine, &key, Some(object));
        // How many of its Pods are ready, in the last view sent at `now`.
        let shown = |kinds: &mut KindHost, engine: &Engine, now: UnixMillis| {
            kinds.tick(now, engine, &channels);
            assert_eq!(
                fetch_request(&kinds.take_actions()),
                None,
                "nothing is read"
            );
            let views = details(&events);
            assert!(views.len() <= 1);
            views.last().map(|view| {
                let ready = Some("kinds.relation.selected_pod_ready");
                let relations = resource(view).relations.iter();
                (relations.filter(|related| related.label.as_deref() == ready)).count()
            })
        };
        assert_eq!(shown(&mut kinds, &engine, NOW), Some(1));
        pod_says(&mut engine, "web-b", "web", true);
        assert_eq!(
            shown(&mut kinds, &engine, NOW + 100),
            None,
            "not at each change"
        );
        pod_says(&mut engine, "web-c", "web", true);
        assert_eq!(shown(&mut kinds, &engine, NOW + 500), Some(3));
        // Another Pod of the namespace changes nothing of it.
        pod_says(&mut engine, "api-a", "api", true);
        assert_eq!(shown(&mut kinds, &engine, NOW + 1_000), None);
        assert_eq!(shown(&mut kinds, &engine, NOW + 1_500), None);
        // Opened again, it is sent again.
        kinds.engine_command(&detail(&key), &engine, NOW);
        assert_eq!(shown(&mut kinds, &engine, NOW + 1_600), Some(3));
    }

    /// The table of an object stops once its page is left: what its row said is not lost, and a
    /// row that goes from a table that runs is.
    #[test]
    fn an_open_object_keeps_what_a_table_that_stopped_said_of_it() {
        let (mut kinds, mut engine, channels) = host();
        let events = channels.ui_handles().events;
        let open = |kinds: &mut KindHost, id: ResourceId, now: UnixMillis| {
            let message = CommandMessage {
                generation: Generation::default(),
                body: Command::OpenKind { kind: id },
            };
            assert!(kinds.intercept(&message, now));
        };
        let every = |kind| TableRef {
            kind,
            namespace: None,
        };
        let sets = ResourceId::of("apps", "replicasets");
        let deployments = ResourceId::of("apps", "deployments");
        let columns = [
            ("Name", "string", 0),
            ("Ready", "string", 0),
            ("Available", "integer", 0),
        ];
        let owner = Some(("Deployment", "web", "uid-web"));
        open(&mut kinds, sets, NOW);
        let set = metadata("web-0", "shop", "uid-web-0", owner, NOW);
        listed(
            &mut kinds,
            &every(sets),
            &server_table(&columns, vec![(json!(["web-0", "0/2", 0]), set)]),
        );
        open(&mut kinds, deployments, NOW);
        let web = metadata("web", "shop", "uid-web", None, NOW);
        listed(
            &mut kinds,
            &every(deployments),
            &server_table(&columns, vec![(json!(["web", "0/2", 0]), web)]),
        );
        kinds.take_actions();
        let key = ObjectKey::namespaced(Kind::Resource(deployments), "shop", "web");
        let object = json!({"apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "web", "namespace": "shop", "uid": "uid-web"},
            "spec": {"replicas": 2}});
        opened(&mut kinds, &engine, &key, Some(object));
        let said = |view: &DetailView| {
            let summary = resource(view);
            let sets = (summary.relations.iter()).filter(|related| related.name == "web-0");
            (summary.severity, sets.count())
        };
        kinds.tick(NOW, &engine, &channels);
        let first = details(&events);
        assert_eq!(
            first.iter().map(said).collect::<Vec<_>>(),
            [(Severity::Failing, 1)]
        );

        // Both tables are left, and stop.
        open(&mut kinds, ResourceId::of("", "services"), NOW);
        let mut now = NOW + KIND_LINGER_MS;
        kinds.tick(now, &engine, &channels);
        assert_eq!(stopped(&kinds.take_actions()), 2);
        now += 1_000;
        pod_says(&mut engine, "web-1-a", "web", false);
        kinds.tick(now, &engine, &channels);
        let later = details(&events);
        let pods = later.last().and_then(|view| resource(view).pods.as_deref());
        assert_eq!(pods.map(|pods| pods.pods.len()), Some(1), "it goes on");
        assert_eq!(later.last().map(said), Some((Severity::Failing, 1)));

        // The ReplicaSets are listed again, without this one.
        open(&mut kinds, sets, now);
        listed(
            &mut kinds,
            &every(sets),
            &server_table(&columns, Vec::new()),
        );
        now += 1_000;
        kinds.tick(now, &engine, &channels);
        assert_eq!(
            details(&events).last().map(said),
            Some((Severity::Failing, 0))
        );
    }

    #[test]
    fn an_object_that_the_network_cuts_is_read_again_when_it_is_back() {
        let (mut kinds, engine, channels) = host();
        let (key, object) = service();
        // Its table says when it changes: nothing else asks for it.
        services_listed(&mut kinds, "7");
        opened(&mut kinds, &engine, &key, None);
        let asks = |kinds: &mut KindHost, now: UnixMillis| {
            kinds.tick(now, &engine, &channels);
            fetch_request(&kinds.take_actions()).is_some()
        };
        answers(&mut kinds, not_read(Code::WatchUnreachable));
        let mut now = NOW + 60_000;
        assert!(!asks(&mut kinds, now), "nothing says that it is back");
        kinds.read_cut_again();
        assert!(asks(&mut kinds, now));
        kinds.read_cut_again();
        answers(&mut kinds, ObjectOutcome::Found(object));
        now += 60_000;
        kinds.read_cut_again();
        assert!(!asks(&mut kinds, now), "once");
        // What the cluster refuses is not asked again.
        answers(&mut kinds, not_read(Code::ReadFailed));
        kinds.read_cut_again();
        assert!(!asks(&mut kinds, now + 60_000));
    }

    fn not_read(code: Code) -> ObjectOutcome {
        ObjectOutcome::Failed(code, kd_api::Params::new())
    }

    /// Opens the table of the Services, with the one of [`service`] at `version`.
    fn services_listed(kinds: &mut KindHost, version: &str) {
        let services = ResourceId::of("", "services");
        let message = CommandMessage {
            generation: Generation::default(),
            body: Command::OpenKind { kind: services },
        };
        assert!(kinds.intercept(&message, NOW));
        let mut row = metadata("web", "shop", "uid-service", None, NOW);
        row["resourceVersion"] = json!(version);
        let table = TableRef {
            kind: services,
            namespace: None,
        };
        let body = server_table(&[("Name", "string", 0)], vec![(json!(["web"]), row)]);
        listed(kinds, &table, &body);
    }

    /// Opened over another page, or without the list of its kind: no row says that it changed.
    #[test]
    fn an_object_that_no_table_follows_is_read_again_every_ten_seconds() {
        let (mut kinds, engine, channels) = host();
        let events = channels.ui_handles().events;
        let (key, object) = service();
        opened(&mut kinds, &engine, &key, Some(object.clone()));
        let asks = |kinds: &mut KindHost, now: UnixMillis| {
            kinds.tick(now, &engine, &channels);
            fetch_request(&kinds.take_actions()).is_some()
        };
        let mut now = NOW + DETAIL_FOLLOW_MS;
        assert!(!asks(&mut kinds, now - 1));
        assert_eq!(details(&events).len(), 1);
        assert!(asks(&mut kinds, now));
        // One read at a time, and the next one waits from the answer.
        now += 3 * DETAIL_FOLLOW_MS;
        assert!(!asks(&mut kinds, now));
        answers(&mut kinds, ObjectOutcome::Found(object.clone()));
        assert!(!asks(&mut kinds, now + DETAIL_FOLLOW_MS - 1));
        assert_eq!(details(&events), [], "nothing changed");
        now += DETAIL_FOLLOW_MS;
        assert!(asks(&mut kinds, now));
        let mut other = object;
        other["spec"]["ports"][0]["port"] = json!(81);
        answers(&mut kinds, ObjectOutcome::Found(other));
        assert!(!asks(&mut kinds, now));
        assert_eq!(details(&events).len(), 1, "it changed");
        // The cluster was busy.
        now += DETAIL_FOLLOW_MS;
        assert!(asks(&mut kinds, now));
        answers(&mut kinds, not_read(Code::ReadFailed));
        assert!(!asks(&mut kinds, now));
        now += DETAIL_FOLLOW_MS;
        assert!(asks(&mut kinds, now));
        answers(&mut kinds, not_read(Code::ReadFailed));

        // Offline: neither without a session, nor while no watch reaches the cluster.
        kinds.set_reached(false);
        now += DETAIL_FOLLOW_MS;
        assert!(!asks(&mut kinds, now));
        kinds.set_reached(true);
        assert!(asks(&mut kinds, now), "it is back");
        answers(&mut kinds, not_read(Code::ReadFailed));
        kinds.set_connected(false);
        now += DETAIL_FOLLOW_MS;
        assert!(!asks(&mut kinds, now));

        // Closed.
        kinds.set_connected(true);
        assert!(asks(&mut kinds, now), "another session");
        kinds.close_detail(now);
        assert!(!asks(&mut kinds, now + DETAIL_FOLLOW_MS));
    }

    #[test]
    fn an_object_is_not_read_again_when_that_says_nothing() {
        let (key, object) = service();
        for outcome in [
            ObjectOutcome::Absent,
            ObjectOutcome::Forbidden(kd_api::Params::new()),
            not_read(Code::DetailTooLarge),
        ] {
            for read_before in [None, Some(object.clone())] {
                let (mut kinds, engine, channels) = host();
                opened(&mut kinds, &engine, &key, read_before);
                answers(&mut kinds, outcome.clone());
                kinds.tick(NOW + DETAIL_FOLLOW_MS, &engine, &channels);
                assert!(kinds.take_actions().is_empty(), "{outcome:?}");
            }
        }

        // Its row says when it changes, for as long as its table can watch.
        let (mut kinds, engine, channels) = host();
        services_listed(&mut kinds, "7");
        opened(&mut kinds, &engine, &key, Some(object));
        let mut now = NOW + DETAIL_FOLLOW_MS;
        let mut asks = |kinds: &mut KindHost| {
            kinds.tick(now, &engine, &channels);
            now += DETAIL_FOLLOW_MS;
            fetch_request(&kinds.take_actions()).is_some()
        };
        assert!(!asks(&mut kinds));
        let feed = |kinds: &mut KindHost, feed: KindFeed| {
            let services = TableRef {
                kind: ResourceId::of("", "services"),
                namespace: None,
            };
            kinds.apply(KindInput::Feed {
                table: services,
                feed,
            });
        };
        let failed = KindStatus::Failed {
            code: Code::WatchError,
        };
        feed(&mut kinds, KindFeed::Status(failed));
        assert!(asks(&mut kinds));
        feed(&mut kinds, KindFeed::Status(KindStatus::Ok));
        answers(&mut kinds, not_read(Code::ReadFailed));
        assert!(!asks(&mut kinds));
    }

    /// A Deployment names it, in a namespace whose Secrets the app does not follow: the engine
    /// could only say that it does not exist.
    #[test]
    fn a_secret_that_nothing_holds_is_read_when_it_opens() {
        for (kind, name) in [(Kind::Secret, "db"), (Kind::ConfigMap, "settings")] {
            let (mut kinds, mut engine, _channels) = host();
            let key = ObjectKey::namespaced(kind, "shop", name);
            let watch = |engine: &mut Engine, seq: u64, op: &str, error: Option<Code>| {
                let delta = json!({"seq": seq, "at_ms": NOW, "kind": kind, "namespace": "shop",
                    "op": op, "error": error});
                engine.apply_delta(&serde_json::from_value(delta).expect("a delta"), NOW);
            };
            // Not watched, then a watch that is refused: this one may still be read.
            for refused in [false, true] {
                if refused {
                    watch(&mut engine, 1, "watch_error", Some(Code::RbacForbidden));
                }
                let to_engine = kinds.engine_command(&detail(&key), &engine, NOW);
                assert_eq!(to_engine.body, Command::CloseDetail, "{kind:?} {refused}");
                // The object alone, never the list of its kind.
                assert!(
                    matches!(kinds.take_actions().as_slice(),
                        [KindAction::FetchDetail { key: read, .. }] if *read == key),
                    "{kind:?} {refused}"
                );
                assert!(kinds.answers_detail(&key, &engine));
                kinds.close_detail(NOW);
            }
            // The watch says which ones exist.
            watch(&mut engine, 2, "init_done", None);
            let to_engine = kinds.engine_command(&detail(&key), &engine, NOW);
            assert_eq!(to_engine.body, Command::OpenDetail { key });
            assert!(kinds.take_actions().is_empty());
        }
    }

    /// The list of the releases is refused, and this one can be read.
    #[test]
    fn the_content_of_a_release_that_no_row_follows_goes_when_it_changes() {
        let (mut kinds, engine, _channels) = host();
        let release = Kind::Resource(kd_api::helm::releases());
        let key = ObjectKey::namespaced(release, "shop", "web");
        let history = |revision: u32| json!({"metadata": {"name": "web"}, "revision": revision});
        opened(&mut kinds, &engine, &key, Some(history(3)));
        assert!(!kinds.take_release_changed());
        answers(&mut kinds, ObjectOutcome::Found(history(3)));
        assert!(!kinds.take_release_changed(), "the same");
        answers(&mut kinds, ObjectOutcome::Found(history(4)));
        assert!(kinds.take_release_changed());
    }

    /// The list of its kind opens with it: the object changed between its read and that list,
    /// whichever is answered first, and its row does not move after that.
    #[test]
    fn an_object_older_than_its_row_is_read_again() {
        for (read, listed, again) in [("104", "104", false), ("99", "104", true)] {
            for list_first in [true, false] {
                let (mut kinds, engine, channels) = host();
                let (key, mut object) = service();
                object["metadata"]["resourceVersion"] = json!(read);
                opened(&mut kinds, &engine, &key, None);
                if list_first {
                    services_listed(&mut kinds, listed);
                }
                answers(&mut kinds, ObjectOutcome::Found(object));
                if !list_first {
                    services_listed(&mut kinds, listed);
                }
                kinds.tick(NOW + DETAIL_READ_AGAIN_MS, &engine, &channels);
                assert_eq!(
                    fetch_request(&kinds.take_actions()).is_some(),
                    again,
                    "{read} {listed} {list_first}"
                );
            }
        }
    }

    /// The read that follows its row does not give it: what is on screen stays, and only what
    /// may pass is asked again.
    #[test]
    fn an_object_that_its_row_asked_for_is_not_asked_for_without_end() {
        for (outcome, again) in [
            (ObjectOutcome::Forbidden(kd_api::Params::new()), false),
            (not_read(Code::DetailTooLarge), false),
            (ObjectOutcome::Absent, false),
            // The network has its own pace (`read_cut_again`).
            (not_read(Code::WatchUnreachable), false),
            (not_read(Code::ReadFailed), true),
        ] {
            // Read once before its row changed, or never.
            for is_read in [true, false] {
                let (mut kinds, engine, channels) = host();
                let (key, mut object) = service();
                object["metadata"]["resourceVersion"] = json!("99");
                let asks = |kinds: &mut KindHost, now: UnixMillis| {
                    kinds.tick(now, &engine, &channels);
                    fetch_request(&kinds.take_actions()).is_some()
                };
                opened(&mut kinds, &engine, &key, is_read.then_some(object));
                services_listed(&mut kinds, "104");
                let mut now = NOW + DETAIL_READ_AGAIN_MS;
                assert_eq!(asks(&mut kinds, now), is_read, "{outcome:?}");
                answers(&mut kinds, outcome.clone());
                now += DETAIL_FOLLOW_MS;
                assert!(!asks(&mut kinds, now - 1), "{outcome:?} {is_read}");
                assert_eq!(asks(&mut kinds, now), again, "{outcome:?} {is_read}");
            }
        }
    }

    /// The account may not read it: its page is empty, and the badge of its header says why.
    #[test]
    fn an_object_that_the_cluster_refuses_says_so() {
        let (mut kinds, engine, channels) = host();
        let events = channels.ui_handles().events;
        let key = ObjectKey::namespaced(Kind::Secret, "shop", "db");
        let shown = |kinds: &mut KindHost, now: UnixMillis| {
            kinds.tick(now, &engine, &channels);
            details(&events).pop().map(|view| view.header.freshness)
        };
        opened(&mut kinds, &engine, &key, None);
        assert_eq!(shown(&mut kinds, NOW), Some(Freshness::Live));
        answers(&mut kinds, ObjectOutcome::Forbidden(kd_api::Params::new()));
        let refused = Freshness::Forbidden { at: NOW };
        assert_eq!(shown(&mut kinds, NOW + 1_000), Some(refused));
        assert_eq!(shown(&mut kinds, NOW + 60_000), None, "said once");
        // Another session may read it.
        kinds.set_connected(false);
        kinds.forget_rows();
        assert_eq!(shown(&mut kinds, NOW + 61_000), Some(Freshness::Live));
        kinds.set_connected(true);
        let secret = json!({"metadata": {"name": "db", "namespace": "shop", "uid": "uid-db"}});
        answers(&mut kinds, ObjectOutcome::Found(secret));
        assert_eq!(shown(&mut kinds, NOW + 62_000), Some(Freshness::Live));
    }

    #[test]
    fn opened_again_a_detail_reads_the_events_that_failed() {
        let (mut kinds, engine, channels) = host();
        let (key, object) = service();
        // Its table says when it changes: nothing else asks for it.
        services_listed(&mut kinds, "7");
        opened(&mut kinds, &engine, &key, None);
        let mut now = NOW;
        for (failed, read_again) in [(Some(Code::ReadFailed), true), (None, false)] {
            kinds.apply(KindInput::Detail {
                request: kinds.last_request,
                outcome: ObjectOutcome::Found(object.clone()),
                events: ObjectEvents {
                    events: Vec::new(),
                    failed,
                },
            });
            for (asked, expected) in [(false, false), (true, read_again)] {
                now += 60_000;
                if asked {
                    kinds.engine_command(&detail(&key), &engine, now);
                }
                kinds.tick(now, &engine, &channels);
                let request = fetch_request(&kinds.take_actions());
                assert_eq!(request.is_some(), expected, "{failed:?}, asked: {asked}");
            }
        }
    }

    /// It said 404 at the second read: what the first one gave stays, marked as deleted.
    #[test]
    fn a_deleted_object_keeps_its_last_content() {
        let (mut kinds, mut engine, channels) = host();
        let events = channels.ui_handles().events;
        pod_says(&mut engine, "web-a", "web", true);
        let (key, object) = service();
        opened(&mut kinds, &engine, &key, Some(object.clone()));
        let shown = |kinds: &mut KindHost, engine: &Engine, now: UnixMillis| {
            kinds.tick(now, engine, &channels);
            details(&events).pop()
        };
        let whole = shown(&mut kinds, &engine, NOW).expect("the object");
        assert_eq!(whole.presence, DetailPresence::Present);
        answers(&mut kinds, ObjectOutcome::Absent);
        let gone = shown(&mut kinds, &engine, NOW + 1_000).expect("it is gone");
        let at = NOW + 1_000;
        assert_eq!(gone.presence, DetailPresence::Deleted { at });
        assert_eq!(
            (&gone.summary, &gone.metadata),
            (&whole.summary, &whole.metadata)
        );
        assert_eq!(kinds.detail_object(&key), None, "nothing acts on it");
        // Nothing moves on it any more, and it keeps the time it went at.
        pod_says(&mut engine, "web-b", "web", true);
        assert_eq!(shown(&mut kinds, &engine, NOW + 2_000), None);
        kinds.engine_command(&detail(&key), &engine, NOW);
        let again = shown(&mut kinds, &engine, NOW + 3_000).expect("sent again");
        assert_eq!(again.presence, DetailPresence::Deleted { at });
        // Another one took its name.
        answers(&mut kinds, ObjectOutcome::Found(object));
        let back = shown(&mut kinds, &engine, NOW + 4_000).expect("the new one");
        assert_eq!(back.presence, DetailPresence::Present);
        assert_eq!(resource(&back).relations.len(), 2);
        // What one user read is not shown to the next one.
        answers(&mut kinds, ObjectOutcome::Absent);
        kinds.forget_rows();
        let other = shown(&mut kinds, &engine, NOW + 5_000).expect("a view");
        assert_eq!(resource(&other).relations, []);

        // Never read: there is nothing to keep.
        kinds.close_detail(NOW);
        opened(&mut kinds, &engine, &key, None);
        answers(&mut kinds, ObjectOutcome::Absent);
        let never = shown(&mut kinds, &engine, NOW + 6_000).expect("a view");
        assert_eq!(never.presence, DetailPresence::NotFound);
    }

    /// The namespaces picked stay across `OpenKind` and filter in memory (no new
    /// list); a kind whose list of every namespace is refused, or is a snapshot, is
    /// listed in each namespace picked alone; with no namespace picked, its refusal
    /// shows.
    #[test]
    fn the_namespace_stays_across_kinds_and_a_refused_list_falls_back_to_it() {
        let (mut kinds, engine, channels) = host();
        let view = channels.kind_view();
        let deployments = ResourceId::of("apps", "deployments");
        let services = ResourceId::of("", "services");
        let every = |kind| TableRef {
            kind,
            namespace: None,
        };
        let only = |kind, namespace: &str| TableRef {
            kind,
            namespace: Some(namespace.to_string()),
        };
        let mut now = NOW;
        fn send(kinds: &mut KindHost, body: Command, now: UnixMillis) {
            let message = CommandMessage {
                generation: Generation::default(),
                body,
            };
            assert!(kinds.intercept(&message, now));
        }
        let namespace = |name: Option<&str>| Command::SetKindNamespace {
            namespace: name.map(NamespaceFilter::one).unwrap_or_default(),
        };
        send(&mut kinds, Command::OpenKind { kind: deployments }, now);
        assert_eq!(started(&kinds.take_actions()), [every(deployments)]);

        // A pick filters what is listed: nothing new is listed.
        send(&mut kinds, namespace(Some("payments")), now);
        assert!(kinds.take_actions().is_empty(), "no new list");
        kinds.tick(now, &engine, &channels);
        let payments = NamespaceFilter::one("payments");
        assert_eq!(view.load().namespace, payments);
        assert_eq!(view.load().table.namespace, payments);

        // Another kind keeps it, listed in every namespace.
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        send(&mut kinds, Command::OpenKind { kind: services }, now);
        assert_eq!(started(&kinds.take_actions()), [every(services)]);
        kinds.tick(now, &engine, &channels);
        assert_eq!(view.load().kind, Some(services));
        assert_eq!(view.load().namespace, payments);

        // Its list of every namespace is refused: the namespace picked alone.
        kinds.apply(KindInput::Feed {
            table: every(services),
            feed: KindFeed::Status(KindStatus::Forbidden {
                verb: "list".to_string(),
            }),
        });
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        assert_eq!(started(&kinds.take_actions()), [only(services, "payments")]);
        send(&mut kinds, namespace(Some("web")), now);
        assert_eq!(started(&kinds.take_actions()), [only(services, "web")]);
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        assert_eq!(view.load().namespace, NamespaceFilter::one("web"));
        assert_eq!(view.load().status, KindStatus::Ok);

        // No namespace: the list of every namespace again, and its refusal shows.
        send(&mut kinds, namespace(None), now);
        assert!(
            started(&kinds.take_actions()).is_empty(),
            "the refused list still lingers"
        );
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        let loaded = view.load();
        assert!(loaded.namespace.is_all());
        assert!(matches!(loaded.status, KindStatus::Forbidden { .. }));

        // A list of every namespace too big to watch (a snapshot) is listed in the
        // namespace picked alone too, so that its rows stay live.
        send(&mut kinds, namespace(Some("payments")), now);
        assert!(
            started(&kinds.take_actions()).is_empty(),
            "the services of payments still linger"
        );
        send(&mut kinds, Command::OpenKind { kind: deployments }, now);
        assert!(
            started(&kinds.take_actions()).is_empty(),
            "the deployments of every namespace still linger"
        );
        kinds.apply(KindInput::Feed {
            table: every(deployments),
            feed: KindFeed::ListDone {
                mode: KindMode::Snapshot {
                    taken_at: now,
                    truncated: false,
                },
            },
        });
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        assert_eq!(
            started(&kinds.take_actions()),
            [only(deployments, "payments")]
        );
    }

    /// A table left while the cluster could be read still runs: opened again offline, it
    /// shows its rows and says that it is offline, until it is listed again.
    #[test]
    fn a_table_opened_again_offline_says_so() {
        let (mut kinds, engine, channels) = host();
        let view = channels.kind_view();
        let deployments = ResourceId::of("apps", "deployments");
        let table = TableRef {
            kind: deployments,
            namespace: None,
        };
        let body = server_table(
            &[("Name", "string", 0)],
            vec![(
                json!(["api"]),
                metadata("api", "payments", "uid-api", None, NOW),
            )],
        );
        let open = |kinds: &mut KindHost, kind| {
            let message = CommandMessage {
                generation: Generation::default(),
                body: Command::OpenKind { kind },
            };
            assert!(kinds.intercept(&message, NOW));
        };
        let mut now = NOW;
        let mut shown = |kinds: &mut KindHost| {
            kinds.tick(now, &engine, &channels);
            now += kd_core::table::PUBLISH_INTERVAL_MS;
            let loaded = view.load();
            (loaded.status.clone(), loaded.table.row_count())
        };
        open(&mut kinds, deployments);
        listed(&mut kinds, &table, &body);
        assert_eq!(shown(&mut kinds), (KindStatus::Ok, 1));

        kinds.set_connected(false);
        open(&mut kinds, ResourceId::of("", "services"));
        assert_eq!(shown(&mut kinds), (KindStatus::Offline, 0));
        open(&mut kinds, deployments);
        assert_eq!(shown(&mut kinds), (KindStatus::Offline, 1));

        kinds.set_connected(true);
        listed(&mut kinds, &table, &body);
        assert_eq!(shown(&mut kinds), (KindStatus::Ok, 1));
    }

    /// The rows one user could read are not shown to another one, whose list is refused.
    #[test]
    fn the_rows_of_another_user_go_before_the_next_list() {
        let (mut kinds, engine, channels) = host();
        let view = channels.kind_view();
        let deployments = ResourceId::of("apps", "deployments");
        let table = TableRef {
            kind: deployments,
            namespace: None,
        };
        let body = server_table(
            &[("Name", "string", 0)],
            vec![(
                json!(["api"]),
                metadata("api", "payments", "uid-api", None, NOW),
            )],
        );
        let message = CommandMessage {
            generation: Generation::default(),
            body: Command::OpenKind { kind: deployments },
        };
        assert!(kinds.intercept(&message, NOW));
        let mut now = NOW;
        let mut shown = |kinds: &mut KindHost| {
            kinds.tick(now, &engine, &channels);
            now += kd_core::table::PUBLISH_INTERVAL_MS;
            let loaded = view.load();
            (loaded.status.clone(), loaded.table.row_count())
        };
        listed(&mut kinds, &table, &body);
        assert_eq!(shown(&mut kinds), (KindStatus::Ok, 1));
        let api = ObjectKey::namespaced(Kind::Resource(deployments), "payments", "api");
        let message = CommandMessage {
            generation: Generation::default(),
            body: Command::OpenDetail { key: api.clone() },
        };
        kinds.engine_command(&message, &engine, NOW);
        kinds.apply(KindInput::Detail {
            request: kinds.last_request,
            outcome: ObjectOutcome::Found(json!({"metadata": {"name": "api"}})),
            events: ObjectEvents::default(),
        });
        assert!(kinds.detail_object(&api).is_some());

        kinds.set_connected(false);
        kinds.forget_rows();
        assert_eq!(kinds.detail_object(&api), None);
        assert_eq!(shown(&mut kinds), (KindStatus::Offline, 0));
        assert!(view.load().table_format, "its columns stay");

        kinds.set_connected(true);
        let started = started(&kinds.take_actions());
        assert!(started.contains(&table), "{started:?}");
        let refused = KindStatus::Forbidden {
            verb: "list".to_string(),
        };
        kinds.apply(KindInput::Feed {
            table,
            feed: KindFeed::Status(refused.clone()),
        });
        assert_eq!(shown(&mut kinds), (refused, 0));
    }

    /// A refused list has no columns yet: opened again, it does not say that the server gives
    /// none.
    #[test]
    fn a_refused_list_opened_again_says_nothing_of_its_columns() {
        let (mut kinds, engine, channels) = host();
        let view = channels.kind_view();
        let nodes = ResourceId::of("", "nodes");
        let refused = KindStatus::Forbidden {
            verb: "list".to_string(),
        };
        let mut now = NOW;
        let mut open = |kinds: &mut KindHost, kind: ResourceId| {
            let message = CommandMessage {
                generation: Generation::default(),
                body: Command::OpenKind { kind },
            };
            assert!(kinds.intercept(&message, now));
            kinds.apply(KindInput::Feed {
                table: TableRef {
                    kind: nodes,
                    namespace: None,
                },
                feed: KindFeed::Status(refused.clone()),
            });
            kinds.tick(now, &engine, &channels);
            now += kd_core::table::PUBLISH_INTERVAL_MS;
            let shown = view.load();
            (shown.kind, shown.status.clone(), shown.table_format)
        };
        let first = open(&mut kinds, nodes);
        assert_eq!(first, (Some(nodes), refused.clone(), true));
        open(&mut kinds, ResourceId::of("apps", "deployments"));
        assert_eq!(open(&mut kinds, nodes), first);
    }

    /// Two namespaces picked on a kind whose list of every namespace is refused: one
    /// table per namespace, shown as one table (the rows of both once each is listed,
    /// a watch change of one passing through); a refusal in one of them shows with the
    /// rows of the other.
    #[test]
    fn two_namespaces_of_a_refused_kind_are_two_tables_shown_as_one() {
        let (mut kinds, engine, channels) = host();
        let view = channels.kind_view();
        let services = ResourceId::of("", "services");
        let table = |namespace: Option<&str>| TableRef {
            kind: services,
            namespace: namespace.map(str::to_string),
        };
        let message = |body| CommandMessage {
            generation: Generation::default(),
            body,
        };
        let mut now = NOW;
        let picked = NamespaceFilter::from_names(["shop", "web"]);
        kinds.intercept(
            &message(Command::SetKindNamespace {
                namespace: picked.clone(),
            }),
            now,
        );
        kinds.intercept(&message(Command::OpenKind { kind: services }), now);
        assert_eq!(started(&kinds.take_actions()), [table(None)]);
        kinds.apply(KindInput::Feed {
            table: table(None),
            feed: KindFeed::Status(KindStatus::Forbidden {
                verb: "list".to_string(),
            }),
        });
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        assert_eq!(
            started(&kinds.take_actions()),
            [table(Some("shop")), table(Some("web"))]
        );
        let service = |namespace: &str, name: &str| {
            (
                json!([name, "ClusterIP"]),
                json!({"name": name, "namespace": namespace, "uid": format!("u-{name}"),
                    "creationTimestamp": format_rfc3339(NOW - DAY).unwrap_or_default()}),
            )
        };
        let columns = [("Name", "string", 0), ("Type", "string", 0)];
        let names = |view: &KindViewCell| -> Vec<String> {
            let mut names: Vec<String> = view
                .load()
                .table
                .rows
                .iter()
                .map(|row| row.key.name.clone())
                .collect();
            names.sort();
            names
        };
        listed(
            &mut kinds,
            &table(Some("shop")),
            &server_table(&columns, vec![service("shop", "cart")]),
        );
        listed(
            &mut kinds,
            &table(Some("web")),
            &server_table(
                &columns,
                vec![service("web", "front"), service("web", "api")],
            ),
        );
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        let loaded = view.load();
        assert_eq!(loaded.namespace, picked);
        assert_eq!(loaded.mode, KindMode::Watching);
        assert_eq!(loaded.status, KindStatus::Ok);
        assert_eq!(names(&view), ["api", "cart", "front"]);

        // A watch change of one table passes through; the other keeps its rows.
        let gone = ObjectKey {
            kind: Kind::Resource(services),
            namespace: Some("web".to_string()),
            name: "api".to_string(),
        };
        kinds.apply(KindInput::Feed {
            table: table(Some("web")),
            feed: KindFeed::Delete(gone),
        });
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        assert_eq!(names(&view), ["cart", "front"]);

        // A refusal in one namespace shows, with the rows of the other.
        kinds.apply(KindInput::Feed {
            table: table(Some("shop")),
            feed: KindFeed::Status(KindStatus::Forbidden {
                verb: "watch".to_string(),
            }),
        });
        now += kd_core::table::PUBLISH_INTERVAL_MS;
        kinds.tick(now, &engine, &channels);
        assert!(matches!(view.load().status, KindStatus::Forbidden { .. }));
        assert_eq!(names(&view), ["cart", "front"]);
    }

    /// The Namespaces of the cluster are held while the host runs: once listed, their
    /// names are the choices of the token (in the kind list), and follow the watch;
    /// refused, there are none (the UI offers the namespaces it sees); opening and
    /// leaving the Namespaces kind never stops that table.
    #[test]
    fn the_namespaces_of_the_cluster_are_held_and_published_with_the_kinds() {
        let (mut kinds, engine, channels) = host();
        let list = channels.kind_list();
        assert_eq!(list.load().namespaces, None, "not listed yet");
        let namespace = |name: &str| {
            (
                json!([name, "Active"]),
                json!({"name": name, "uid": format!("u-{name}"),
                    "creationTimestamp": format_rfc3339(NOW - DAY).unwrap_or_default()}),
            )
        };
        let columns = [("Name", "string", 0), ("Status", "string", 0)];
        listed(
            &mut kinds,
            &namespaces_table(),
            &server_table(&columns, vec![namespace("web"), namespace("default")]),
        );
        assert_eq!(
            list.load().namespaces.as_deref(),
            Some(&["default".to_string(), "web".to_string()][..])
        );
        kinds.apply(KindInput::Feed {
            table: namespaces_table(),
            feed: KindFeed::Delete(ObjectKey {
                kind: Kind::Resource(namespaces_kind()),
                namespace: None,
                name: "web".to_string(),
            }),
        });
        assert_eq!(
            list.load().namespaces.as_deref(),
            Some(&["default".to_string()][..])
        );
        // One that is being deleted is told apart, with its time.
        assert!(kinds.deleting_namespaces().is_empty());
        let leaving = json!({"name": "web", "uid": "u-web",
            "deletionTimestamp": format_rfc3339(NOW).unwrap_or_default()});
        listed(
            &mut kinds,
            &namespaces_table(),
            &server_table(
                &columns,
                vec![
                    (json!(["web", "Terminating"]), leaving),
                    namespace("default"),
                ],
            ),
        );
        let deleting: Vec<(String, UnixMillis)> = (kinds.deleting_namespaces().into_iter())
            .map(|object| (object.key.name, object.at))
            .collect();
        assert_eq!(deleting, [("web".to_string(), NOW)]);
        assert!(kinds.is_namespace_table(&namespaces_table()));
        // Discovery again: the names stay.
        kinds.apply(KindInput::Kinds(discovered_kinds()));
        assert!(list.load().namespaces.is_some());

        // Opened and left: the table lingers like any other, then keeps running.
        let message = |body| CommandMessage {
            generation: Generation::default(),
            body,
        };
        kinds.intercept(
            &message(Command::OpenKind {
                kind: namespaces_kind(),
            }),
            NOW,
        );
        assert!(started(&kinds.take_actions()).is_empty(), "already running");
        kinds.intercept(&message(Command::CloseKind), NOW);
        kinds.tick(NOW + KIND_LINGER_MS + 1, &engine, &channels);
        assert_eq!(stopped(&kinds.take_actions()), 0);

        // Refused: no choices from the cluster.
        kinds.apply(KindInput::Feed {
            table: namespaces_table(),
            feed: KindFeed::Status(KindStatus::Forbidden {
                verb: "watch".to_string(),
            }),
        });
        assert_eq!(list.load().namespaces, None);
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

    /// A scale or a restart resolves its target from what the host holds, with no
    /// request: the uid and the replicas of the row, then of the detail read; the HPAs
    /// of the namespace that target it and its Argo CD tracking (a scale only).
    #[test]
    fn a_scale_or_restart_target_comes_from_what_the_host_holds() {
        use kd_api::Code;
        use kd_api::protected::{ProtectedAction, WriteNote};

        use crate::live_runtime::write_target::resolve;

        let (mut kinds, engine, _channels) = host();
        let deployments = ResourceId::of("apps", "deployments");
        let in_payments = |kind: ResourceId, name: &str| ObjectKey {
            kind: Kind::Resource(kind),
            namespace: Some("payments".to_string()),
            name: name.to_string(),
        };
        let key = in_payments(deployments, "checkout");
        let scale = ProtectedAction::Scale {
            object: key.clone(),
            replicas: 5,
        };
        let code = |kinds: &KindHost, action: &ProtectedAction| {
            resolve(kinds, action, NOW).err().map(|(code, _)| code)
        };
        // Nothing held: no uid, nothing to send.
        assert_eq!(code(&kinds, &scale), Some(Code::ProtectedUidUnknown));

        // The Deployments listed: the uid and the replicas of the row.
        let open = |kind: ResourceId| CommandMessage {
            generation: Generation::default(),
            body: Command::OpenKind { kind },
        };
        assert!(kinds.intercept(&open(deployments), NOW));
        let table = started(&kinds.take_actions()).remove(0);
        let row = |name: &str, ready: &str, number: u64| {
            (
                json!([name, ready, 1, 1, "10d"]),
                json!({"name": name, "namespace": "payments",
                    "uid": format!("00000000-0000-4000-8000-{number:012x}"),
                    "creationTimestamp": format_rfc3339(NOW - DAY).unwrap_or_default()}),
            )
        };
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Ready", "string", 0),
                ("Up-to-date", "integer", 0),
                ("Available", "integer", 0),
                ("Age", "string", 0),
            ],
            vec![row("checkout", "1/3", 2), row("worker", "1/1", 3)],
        );
        listed(&mut kinds, &table, &body);
        let target = resolve(&kinds, &scale, NOW).expect("a target");
        assert_eq!(target.uid, "00000000-0000-4000-8000-000000000002");
        assert_eq!(target.replicas, Some(3));
        assert_eq!(target.kind_name, "Deployment");
        assert_eq!(
            (
                target.group.as_str(),
                target.plural.as_str(),
                target.namespace.as_deref()
            ),
            ("apps", "deployments", Some("payments"))
        );
        assert!(target.notes.is_empty());

        // The HPAs listed: the one of the namespace that targets it is a note.
        let hpas = ResourceId::of("autoscaling", "horizontalpodautoscalers");
        assert!(kinds.intercept(&open(hpas), NOW));
        let table = started(&kinds.take_actions()).remove(0);
        let hpa = |name: &str, namespace: &str, reference: &str, number: u64| {
            (
                json!([name, reference, "cpu: 40%/80%", 2, 10, 3, "10d"]),
                json!({"name": name, "namespace": namespace,
                    "uid": format!("00000000-0000-4000-8000-{number:012x}"),
                    "creationTimestamp": format_rfc3339(NOW - DAY).unwrap_or_default()}),
            )
        };
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Reference", "string", 0),
                ("Targets", "string", 0),
                ("MinPods", "integer", 0),
                ("MaxPods", "integer", 0),
                ("Replicas", "integer", 0),
                ("Age", "string", 0),
            ],
            vec![
                hpa("checkout-cpu", "payments", "Deployment/checkout", 10),
                hpa("worker", "payments", "Deployment/worker", 11),
                hpa("checkout", "shop", "Deployment/checkout", 12),
            ],
        );
        listed(&mut kinds, &table, &body);
        let target = resolve(&kinds, &scale, NOW).expect("a target");
        assert_eq!(
            target.notes,
            [WriteNote::Autoscaler {
                name: "checkout-cpu".to_string()
            }]
        );

        // The detail read: its `spec.replicas`, and the Argo CD Application it tracks.
        kinds.engine_command(&detail(&key), &engine, NOW);
        let request = fetch_request(&kinds.take_actions()).expect("a FetchDetail");
        let mut object = json!({"apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "checkout", "namespace": "payments",
                "uid": "00000000-0000-4000-8000-000000000002",
                "annotations": {
                    "argocd.argoproj.io/tracking-id": "shop:apps/Deployment:payments/checkout",
                    "kubectl.kubernetes.io/last-applied-configuration": "{}"}},
            "spec": {"replicas": 4}});
        sanitize_object(&mut object, false);
        kinds.apply(KindInput::Detail {
            request,
            outcome: ObjectOutcome::Found(object),
            events: ObjectEvents::default(),
        });
        let target = resolve(&kinds, &scale, NOW).expect("a target");
        assert_eq!(target.replicas, Some(4));
        assert_eq!(
            target.notes,
            [
                WriteNote::Autoscaler {
                    name: "checkout-cpu".to_string()
                },
                WriteNote::ArgoCd {
                    application: Some("shop".to_string())
                }
            ]
        );
        // A restart has no note.
        let restart = ProtectedAction::Restart {
            object: key.clone(),
        };
        let target = resolve(&kinds, &restart, NOW).expect("a target");
        assert_eq!(target.uid, "00000000-0000-4000-8000-000000000002");
        assert!(target.notes.is_empty());

        // A kind the action does not apply to, a name that cannot go in the path.
        let daemon_set = in_payments(ResourceId::of("apps", "daemonsets"), "agent");
        let refused = [
            ProtectedAction::Scale {
                object: daemon_set,
                replicas: 1,
            },
            ProtectedAction::Restart {
                object: in_payments(ResourceId::of("apps", "replicasets"), "checkout-1"),
            },
            ProtectedAction::Scale {
                object: in_payments(deployments, "a/b"),
                replicas: 1,
            },
            ProtectedAction::Delete { object: key },
        ];
        for action in refused {
            assert_eq!(
                code(&kinds, &action),
                Some(Code::ProtectedInvalidTarget),
                "{action:?}"
            );
        }
    }

    /// A cordon resolves a Node (no namespace), a suspend and a trigger a CronJob, from
    /// the rows held: the uid, the name of the Job of a trigger (the clock given), the
    /// Argo CD note of a suspend. Nothing is sent.
    #[test]
    fn a_cordon_suspend_or_trigger_target_comes_from_what_the_host_holds() {
        use kd_api::Code;
        use kd_api::protected::{ProtectedAction, WriteNote};
        use kd_core::trigger::manual_job_name;

        use crate::live_runtime::write_target::resolve;

        let (mut kinds, _engine, _channels) = host();
        let nodes = ResourceId::of("", "nodes");
        let cron_jobs = ResourceId::of("batch", "cronjobs");
        let node = ObjectKey::cluster(Kind::Resource(nodes), "worker-1");
        let cron_job = ObjectKey::namespaced(Kind::Resource(cron_jobs), "payments", "backup");
        let cordon = ProtectedAction::Cordon {
            object: node.clone(),
            unschedulable: true,
        };
        let trigger = ProtectedAction::Trigger {
            object: cron_job.clone(),
        };
        let suspend = ProtectedAction::Suspend {
            object: cron_job.clone(),
            suspend: true,
        };
        let code = |kinds: &KindHost, action: &ProtectedAction| {
            resolve(kinds, action, NOW).err().map(|(code, _)| code)
        };
        assert_eq!(code(&kinds, &cordon), Some(Code::ProtectedUidUnknown));
        assert_eq!(code(&kinds, &trigger), Some(Code::ProtectedUidUnknown));

        let open = |kind: ResourceId| CommandMessage {
            generation: Generation::default(),
            body: Command::OpenKind { kind },
        };
        assert!(kinds.intercept(&open(nodes), NOW));
        let table = started(&kinds.take_actions()).remove(0);
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Status", "string", 0),
                ("Age", "string", 0),
            ],
            vec![(
                json!(["worker-1", "Ready", "10d"]),
                json!({"name": "worker-1", "uid": "00000000-0000-4000-8000-000000000021",
                    "creationTimestamp": format_rfc3339(NOW - DAY).unwrap_or_default()}),
            )],
        );
        listed(&mut kinds, &table, &body);
        let target = resolve(&kinds, &cordon, NOW).expect("a target");
        assert_eq!(
            (
                target.group.as_str(),
                target.plural.as_str(),
                target.namespace.as_deref(),
                target.kind_name.as_str(),
                target.uid.as_str(),
            ),
            (
                "",
                "nodes",
                None,
                "Node",
                "00000000-0000-4000-8000-000000000021"
            )
        );
        assert!(target.job.is_none() && target.notes.is_empty() && target.replicas.is_none());

        assert!(kinds.intercept(&open(cron_jobs), NOW));
        let table = started(&kinds.take_actions()).remove(0);
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Schedule", "string", 0),
                ("Suspend", "boolean", 0),
                ("Age", "string", 0),
            ],
            vec![(
                json!(["backup", "0 3 * * *", false, "10d"]),
                json!({"name": "backup", "namespace": "payments",
                    "uid": "00000000-0000-4000-8000-000000000022",
                    "labels": {"argocd.argoproj.io/instance": "ops"},
                    "creationTimestamp": format_rfc3339(NOW - DAY).unwrap_or_default()}),
            )],
        );
        listed(&mut kinds, &table, &body);
        let target = resolve(&kinds, &trigger, NOW).expect("a target");
        assert_eq!(target.uid, "00000000-0000-4000-8000-000000000022");
        assert_eq!(target.kind_name, "CronJob");
        assert_eq!(target.job, Some(manual_job_name("backup", NOW)));
        assert!(target.notes.is_empty(), "a trigger has no note");
        let request = target.trigger_request().expect("a trigger request");
        assert_eq!(
            (request.namespace.as_str(), request.cron_job.as_str()),
            ("payments", "backup")
        );
        // A suspend: the Argo CD note of its row, no Job.
        let target = resolve(&kinds, &suspend, NOW).expect("a target");
        assert_eq!(target.job, None);
        assert_eq!(
            target.notes,
            [WriteNote::ArgoCd {
                application: Some("ops".to_string())
            }]
        );

        // A cordon of a CronJob or of a namespaced Node, a trigger of a Node: refused.
        for action in [
            ProtectedAction::Cordon {
                object: cron_job.clone(),
                unschedulable: false,
            },
            ProtectedAction::Cordon {
                object: ObjectKey::namespaced(Kind::Resource(nodes), "payments", "worker-1"),
                unschedulable: false,
            },
            ProtectedAction::Trigger { object: node },
            ProtectedAction::Suspend {
                object: ObjectKey::cluster(Kind::Resource(cron_jobs), "backup"),
                suspend: false,
            },
        ] {
            assert_eq!(
                code(&kinds, &action),
                Some(Code::ProtectedInvalidTarget),
                "{action:?}"
            );
        }
    }

    /// A group resolves the rows checked in the open table by the resolvers of the single
    /// actions, from one index: the same targets. It skips what the app knows is already
    /// done and says so; two Jobs of one group never have the same name.
    #[test]
    fn a_group_resolves_each_checked_object_as_its_single_action() {
        use kd_api::Code;
        use kd_api::group::{GroupAction, GroupNote, GroupReason, OwnerCount};
        use kd_api::view::CheckChange;

        use crate::live_runtime::group_target::{GroupTarget, ResolvedGroup, resolve};
        use crate::live_runtime::{delete_target, write_target};

        let (mut kinds, engine, _channels) = host();
        let created = format_rfc3339(NOW - DAY).unwrap_or_default();
        let uid = |number: u64| format!("00000000-0000-4000-8000-{number:012x}");
        let open = |kinds: &mut KindHost, kind: ResourceId, body: &Value| {
            let message = |body| CommandMessage {
                generation: Generation::default(),
                body,
            };
            assert!(kinds.intercept(&message(Command::OpenKind { kind }), NOW));
            let table = started(&kinds.take_actions()).remove(0);
            listed(kinds, &table, body);
            let check = Command::CheckRows {
                table: TableId::Resources,
                serial: 1,
                change: CheckChange::Shown { checked: true },
            };
            assert!(kinds.intercept(&message(check), NOW));
        };
        let group = |kinds: &KindHost, action: GroupAction| {
            resolve(&engine, kinds, TableId::Resources, action, NOW)
        };
        // Each object of a group is the one its single action resolves.
        let as_single = |kinds: &KindHost, action: GroupAction, group: &ResolvedGroup| {
            for object in &group.objects {
                match &object.target {
                    GroupTarget::Delete(target) => assert_eq!(
                        Ok(target),
                        delete_target::resolve(&engine, kinds, &object.key, None).as_ref()
                    ),
                    GroupTarget::Write(target) => assert_eq!(
                        Ok(target),
                        write_target::resolve(kinds, &action.on(object.key.clone()), NOW).as_ref()
                    ),
                }
            }
        };
        let names = |group: &ResolvedGroup| -> Vec<String> {
            group
                .objects
                .iter()
                .map(|object| object.key.name.clone())
                .collect()
        };
        let skipped = |group: &ResolvedGroup| -> Vec<(Code, Vec<String>)> {
            let names =
                |reason: &GroupReason| reason.objects.iter().map(|key| key.name.clone()).collect();
            group
                .skipped
                .iter()
                .map(|reason| (reason.code, names(reason)))
                .collect()
        };
        let one = |code: Code, name: &str| (code, vec![name.to_string()]);

        // Nothing checked.
        let nothing = Some(Code::GroupNothingToSend);
        let code = |result: Result<ResolvedGroup, (Code, kd_api::Params)>| {
            result.err().map(|(code, _)| code)
        };
        assert_eq!(code(group(&kinds, GroupAction::Delete)), nothing);

        // Nodes: a cordoned one, one whose uid is not known.
        let node = |name: &str, status: &str, uid: Option<String>| {
            let mut meta = json!({"name": name, "creationTimestamp": created});
            if let Some(uid) = uid {
                meta["uid"] = json!(uid);
            }
            (json!([name, status, "10d"]), meta)
        };
        let status = [
            ("Name", "string", 0),
            ("Status", "string", 0),
            ("Age", "string", 0),
        ];
        let body = server_table(
            &status,
            vec![
                node("worker-1", "Ready", Some(uid(1))),
                node("worker-2", "Ready,SchedulingDisabled", Some(uid(2))),
                node("worker-3", "Ready", None),
            ],
        );
        open(&mut kinds, ResourceId::of("", "nodes"), &body);
        let cordon = |unschedulable| GroupAction::Cordon { unschedulable };
        let resolved = group(&kinds, cordon(true)).expect("a group");
        assert_eq!(names(&resolved), ["worker-1"]);
        as_single(&kinds, cordon(true), &resolved);
        let mut reasons = skipped(&resolved);
        reasons.sort();
        let mut expected = [
            one(Code::GroupAlreadyCordoned, "worker-2"),
            one(Code::ProtectedUidUnknown, "worker-3"),
        ];
        expected.sort();
        assert_eq!(reasons, expected);
        let resolved = group(&kinds, cordon(false)).expect("a group");
        assert_eq!(names(&resolved), ["worker-2"]);
        assert!(skipped(&resolved).contains(&one(Code::GroupAlreadyUncordoned, "worker-1")));
        // The kind does not take the action: every object is skipped.
        assert_eq!(code(group(&kinds, GroupAction::Restart)), nothing);

        // CronJobs: two long names cut to the same Job name, and a suspended one.
        let long = "a-very-long-cron-job-name-that-does-not-fit-in-the-name";
        let cron_job = |name: &str, suspend: bool, number: u64| {
            (
                json!([name, "0 3 * * *", suspend, "10d"]),
                json!({"name": name, "namespace": "payments", "uid": uid(number),
                    "labels": {"argocd.argoproj.io/instance": "ops"},
                    "creationTimestamp": created}),
            )
        };
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Schedule", "string", 0),
                ("Suspend", "boolean", 0),
                ("Age", "string", 0),
            ],
            vec![
                cron_job(&format!("{long}-1"), false, 11),
                cron_job(&format!("{long}-2"), false, 12),
                cron_job("backup", true, 13),
            ],
        );
        open(&mut kinds, ResourceId::of("batch", "cronjobs"), &body);
        let resolved = group(&kinds, GroupAction::Trigger).expect("a group");
        assert_eq!(resolved.objects.len(), 3);
        assert!(resolved.notes.is_empty());
        let jobs: BTreeSet<String> = resolved
            .objects
            .iter()
            .filter_map(|object| match &object.target {
                GroupTarget::Write(target) => target.job.clone(),
                GroupTarget::Delete(_) => None,
            })
            .collect();
        assert_eq!(jobs.len(), 3, "{jobs:?}");
        assert!(jobs.iter().all(|job| job.len() <= 63), "{jobs:?}");
        let suspend = |suspend| GroupAction::Suspend { suspend };
        let resolved = group(&kinds, suspend(true)).expect("a group");
        as_single(&kinds, suspend(true), &resolved);
        assert_eq!(resolved.objects.len(), 2);
        assert_eq!(
            skipped(&resolved),
            [one(Code::GroupAlreadySuspended, "backup")]
        );
        assert_eq!(
            resolved.notes,
            [GroupNote::ArgoCd {
                objects: 2,
                applications: vec!["ops".to_string()],
                more: 0,
            }]
        );
        let resolved = group(&kinds, suspend(false)).expect("a group");
        assert_eq!(names(&resolved), ["backup"]);
        assert_eq!(skipped(&resolved)[0].0, Code::GroupAlreadyActive);
        assert_eq!(skipped(&resolved)[0].1.len(), 2);

        // Deployments: the HPA that drives one, a count already right, and what a delete
        // of them does.
        let hpas = ResourceId::of("autoscaling", "horizontalpodautoscalers");
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Reference", "string", 0),
                ("Age", "string", 0),
            ],
            vec![(
                json!(["checkout-cpu", "Deployment/checkout", "10d"]),
                json!({"name": "checkout-cpu", "namespace": "payments", "uid": uid(20),
                    "creationTimestamp": created}),
            )],
        );
        open(&mut kinds, hpas, &body);
        let deployment = |name: &str, ready: &str, number: u64| {
            (
                json!([name, ready, 1, 1, "10d"]),
                json!({"name": name, "namespace": "payments", "uid": uid(number),
                    "ownerReferences": [{"apiVersion": "v1", "kind": "Shop", "name": "eu",
                        "uid": uid(99), "controller": true}],
                    "creationTimestamp": created}),
            )
        };
        let body = server_table(
            &[
                ("Name", "string", 0),
                ("Ready", "string", 0),
                ("Up-to-date", "integer", 0),
                ("Available", "integer", 0),
                ("Age", "string", 0),
            ],
            vec![
                deployment("checkout", "1/3", 21),
                deployment("worker", "1/5", 22),
            ],
        );
        open(&mut kinds, ResourceId::of("apps", "deployments"), &body);
        let scale = |replicas| GroupAction::Scale { replicas };
        let resolved = group(&kinds, scale(5)).expect("a group");
        as_single(&kinds, scale(5), &resolved);
        assert_eq!(names(&resolved), ["checkout"]);
        assert_eq!(resolved.objects[0].shown(scale(5)).replicas, Some(3));
        assert_eq!(
            skipped(&resolved),
            [one(Code::GroupAlreadyScaled, "worker")]
        );
        assert_eq!(
            resolved.notes,
            [GroupNote::Autoscalers {
                objects: 1,
                names: vec!["checkout-cpu".to_string()],
                more: 0,
            }]
        );
        assert_eq!(
            code(group(&kinds, scale(kd_api::protected::MAX_REPLICAS + 1))),
            nothing,
            "no more than a single scale"
        );
        let resolved = group(&kinds, GroupAction::Delete).expect("a group");
        as_single(&kinds, GroupAction::Delete, &resolved);
        assert_eq!(names(&resolved), ["checkout", "worker"]);
        assert_eq!(
            resolved.notes,
            [
                GroupNote::Recreated {
                    objects: 2,
                    owners: vec![OwnerCount {
                        kind: "Shop".to_string(),
                        name: "eu".to_string(),
                        count: 2,
                    }],
                    more: 0,
                },
                GroupNote::Dependents {
                    objects: 2,
                    known: None,
                },
            ]
        );

        // More than one action takes: refused before anything is resolved.
        let rows = (0..=kd_api::group::MAX_GROUP_OBJECTS)
            .map(|number| node(&format!("worker-{number}"), "Ready", Some(uid(1))))
            .collect();
        let body = server_table(&status, rows);
        open(&mut kinds, ResourceId::of("", "persistentvolumes"), &body);
        let (code, params) = group(&kinds, GroupAction::Delete).expect_err("too many objects");
        assert_eq!(code, Code::GroupTooMany);
        assert_eq!(
            params,
            kd_api::Params::from([
                ("count".to_string(), "1000".to_string()),
                ("total".to_string(), "1001".to_string()),
            ])
        );
    }
}
