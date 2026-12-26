//! The generic table of the open kind, on the engine thread of a host: the rows of the
//! fetcher ([`KindFeed`]), the core table rules (filter, sort, freeze, selection)
//! and the published [`KindView`].
//!
//! The namespaces picked for every list ([`KindBrowser::set_namespace`]) limit the rows
//! of a namespaced kind in memory ([`Table::set_namespace`]), as on the Pods and External
//! Secrets lists: the rows are usually listed in every namespace, so other namespaces are
//! a filter change, not a new list. They stay when another kind opens. When the list of
//! every namespace cannot serve them, the host lists each namespace picked alone and
//! sends the rows of those tables here as one ([`KindBrowser::open`] with their scope).
//!
//! The rows of the Nodes also show the CPU and memory used, which no Node object holds
//! ([`KindBrowser::set_node_meters`]), and those of the PersistentVolumeClaims how full their
//! volumes are ([`KindBrowser::set_volumes`]).
//!
//! Rows live in memory only: nothing here writes the store.

use std::collections::{BTreeMap, HashMap};

use kd_api::resources::{
    ColumnDef, GenericRow, KindMode, KindStatus, KindView, KindViewCell, ResourceKind,
};
use kd_api::usage::Meters;
use kd_api::view::{NamespaceFilter, TableId};
use kd_api::volume_usage::VolumeUse;
use kd_api::{CommandMessage, ObjectKey, UnixMillis};

use crate::table::{CommandOutcome, PUBLISH_INTERVAL_MS, Table, is_stale_command};
use crate::usage_history::{ClaimFacts, VolumesSeen};

/// The plural name of the PersistentVolumeClaims.
const CLAIMS: &str = "persistentvolumeclaims";

/// What the fetcher of a kind (the live list and watch) sends.
#[derive(Debug, Clone, PartialEq)]
pub enum KindFeed {
    /// A list starts (the first one, a relist after 410, a "Rafraîchir"): rows are
    /// buffered until [`KindFeed::ListDone`] and then replace the table at once.
    ListStarted,
    /// The columns changed (the first page, or a page with other columns).
    Columns {
        /// The columns, primary first.
        columns: Vec<ColumnDef>,
        /// How many are shown by default.
        primary: usize,
        /// `false` after a 406 on `as=Table`.
        table_format: bool,
    },
    /// Rows of a list page.
    Rows(Vec<GenericRow>),
    /// The list is complete: `Watching` or `Snapshot` from now on.
    ListDone {
        /// The new mode.
        mode: KindMode,
    },
    /// An object was added or changed (watch).
    Upsert(Box<GenericRow>),
    /// An object was deleted (watch).
    Delete(ObjectKey),
    /// The list or the watch could not be read (403, offline, a failure).
    Status(KindStatus),
}

/// The generic table of one host.
#[derive(Debug)]
pub struct KindBrowser {
    kind: Option<ResourceKind>,
    /// The namespaces the rows were listed in (empty: every namespace).
    scope: NamespaceFilter,
    /// The namespaces picked (empty: every namespace), kept across kinds.
    namespace: NamespaceFilter,
    columns: Vec<ColumnDef>,
    primary: usize,
    table_format: bool,
    mode: KindMode,
    status: KindStatus,
    table: Table<GenericRow>,
    /// The uid of the checked rows of the previous table of the same kind, by key, until
    /// their rows are read again: an object replaced in between loses its check.
    carried_uids: BTreeMap<ObjectKey, String>,
    /// Rows of a list in progress, by key.
    buffer: Option<BTreeMap<ObjectKey, GenericRow>>,
    /// What each Node uses, is asked for and offers, by its name.
    node_meters: HashMap<String, Meters>,
    /// How full the volumes of the claims are.
    volumes: VolumesSeen,
    context_gen: u64,
    view_gen: u64,
    rows_changed: bool,
    /// Only the CPU and memory of the rows changed, or how full their volumes are: published, but
    /// not counted as a change
    /// of the objects.
    meters_changed: bool,
    header_changed: bool,
    last_publish_at: Option<UnixMillis>,
}

/// What a publish changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Published {
    /// Rows, filter, sort or selection changed: `ViewPublished` with
    /// [`TableId::Resources`].
    pub rows: bool,
    /// Columns, mode, status or namespace changed: `KindTableUpdated`.
    pub header: bool,
}

impl Default for KindBrowser {
    fn default() -> Self {
        KindBrowser::new()
    }
}

impl KindBrowser {
    /// No kind open.
    pub fn new() -> Self {
        KindBrowser {
            kind: None,
            scope: NamespaceFilter::all(),
            namespace: NamespaceFilter::all(),
            columns: Vec::new(),
            primary: 0,
            table_format: true,
            mode: KindMode::Closed,
            status: KindStatus::Ok,
            table: Table::new(TableId::Resources),
            carried_uids: BTreeMap::new(),
            buffer: None,
            node_meters: HashMap::new(),
            volumes: VolumesSeen::default(),
            context_gen: 0,
            view_gen: 0,
            rows_changed: true,
            meters_changed: false,
            header_changed: true,
            last_publish_at: None,
        }
    }

    /// The open kind.
    pub fn kind(&self) -> Option<&ResourceKind> {
        self.kind.as_ref()
    }

    /// The namespaces picked (empty: every namespace), whatever the kind open.
    pub fn namespace(&self) -> &NamespaceFilter {
        &self.namespace
    }

    /// The namespaces the rows were listed in (empty: every namespace).
    pub fn scope(&self) -> &NamespaceFilter {
        &self.scope
    }

    /// Picks the namespaces of every generic table (empty: every namespace). They limit
    /// the rows of a namespaced kind in memory (a filter change: no new list); a
    /// cluster-scoped kind ignores them. Returns whether they changed.
    pub fn set_namespace(&mut self, namespace: NamespaceFilter) -> bool {
        if self.namespace == namespace {
            return false;
        }
        self.namespace = namespace;
        if self.table.set_namespace(self.rows_namespace()) {
            self.rows_changed = true;
        }
        self.header_changed = true;
        true
    }

    /// The namespaces the rows of the open kind are limited to: those picked, for a
    /// namespaced kind.
    fn rows_namespace(&self) -> NamespaceFilter {
        if self.kind.as_ref().is_some_and(|kind| kind.namespaced) {
            self.namespace.clone()
        } else {
            NamespaceFilter::all()
        }
    }

    /// The columns, primary first.
    pub fn columns(&self) -> &[ColumnDef] {
        &self.columns
    }

    /// The current rows (deleted rows kept greyed are not returned).
    pub fn rows(&self) -> impl Iterator<Item = &GenericRow> {
        self.table_rows()
    }

    /// The rows checked for a group action: in the order of the list, then the hidden
    /// ones by key.
    pub fn checked(&self) -> Vec<ObjectKey> {
        self.table.checked()
    }

    /// Unchecks these rows: their group action was accepted.
    pub fn uncheck(&mut self, keys: &[ObjectKey]) {
        if self.table.uncheck(keys) {
            self.rows_changed = true;
        }
    }

    /// The context generation the views are published with. A new one is another context
    /// or another identity: nothing stays checked, since the user checked the rows to act
    /// with the rights of the previous one.
    pub fn set_context_gen(&mut self, context_gen: u64) {
        if self.context_gen != context_gen {
            self.context_gen = context_gen;
            self.table.clear_checks();
            self.rows_changed = true;
            self.header_changed = true;
        }
    }

    /// Opens a kind listed in `scope` (empty: every namespace; else one table per
    /// namespace, whose rows the host sends as one): the rows of the previous list go
    /// away. Opening the same list again keeps everything; the same kind listed in
    /// another scope keeps its filter, its sort, its saved view and its checked rows. The
    /// namespaces picked stay, and limit the rows of a namespaced kind.
    pub fn open(&mut self, kind: ResourceKind, scope: NamespaceFilter) {
        if self.kind.as_ref().map(|open| open.id) == Some(kind.id) && self.scope == scope {
            return;
        }
        let same_kind = self.kind.as_ref().map(|open| open.id) == Some(kind.id);
        let (filter, sort, view) = (
            self.table.filter().to_string(),
            self.table.sort(),
            self.table.view(),
        );
        self.kind = Some(kind);
        self.scope = scope;
        let previous = std::mem::replace(&mut self.table, Table::new(TableId::Resources));
        self.table.set_namespace(self.rows_namespace());
        if same_kind {
            // Another scope of the same kind keeps the filter, the sort, the saved view
            // and the checked rows, hidden until their rows are read again.
            self.table.set_filter(&filter);
            self.table.set_sort(sort);
            self.table.set_view(view);
            self.table.carry_checks(&previous);
            for key in previous.checked() {
                if let Some(uid) = previous.get(&key).and_then(|row| row.uid.clone()) {
                    self.carried_uids.insert(key, uid);
                }
            }
        } else {
            self.carried_uids.clear();
            self.columns.clear();
            self.primary = 0;
            self.table_format = true;
        }
        self.buffer = None;
        self.mode = KindMode::Loading { received: 0 };
        self.status = KindStatus::Ok;
        self.rows_changed = true;
        self.header_changed = true;
    }

    /// Closes the table; the namespaces picked stay for the next kind.
    pub fn close(&mut self) {
        if self.kind.is_none() {
            return;
        }
        *self = KindBrowser {
            namespace: std::mem::take(&mut self.namespace),
            node_meters: std::mem::take(&mut self.node_meters),
            volumes: std::mem::take(&mut self.volumes),
            context_gen: self.context_gen,
            view_gen: self.view_gen,
            ..KindBrowser::new()
        };
    }

    /// Whether the open table lists the Nodes.
    fn shows_nodes(&self) -> bool {
        self.shows("nodes")
    }

    /// Whether the open table lists the core kind `plural`.
    fn shows(&self, plural: &str) -> bool {
        self.kind
            .as_ref()
            .is_some_and(|kind| kind.group.is_empty() && kind.plural == plural)
    }

    /// Takes how full the volumes are after a reading of the Prometheus, and writes it into the
    /// rows when the PersistentVolumeClaims are open.
    pub fn set_volumes(&mut self, volumes: VolumesSeen) {
        self.volumes = volumes;
        if !self.shows(CLAIMS) {
            return;
        }
        let found: Vec<(ObjectKey, Option<VolumeUse>)> = self
            .table_rows()
            .map(|row| (row.key.clone(), self.volume_of(row)))
            .collect();
        for (key, volume) in found {
            self.meters_changed |= self.table.refresh(&key, |row| row.volume = volume);
        }
    }

    fn volume_of(&self, row: &GenericRow) -> Option<VolumeUse> {
        let facts = ClaimFacts::of_row(row, &self.columns);
        self.volumes.of(&row.key, facts)
    }

    /// Takes the CPU and memory of the Nodes after a reading of metrics-server, and writes
    /// them into the rows when the Nodes are open.
    pub fn set_node_meters(&mut self, meters: impl IntoIterator<Item = (String, Meters)>) {
        self.node_meters = meters.into_iter().collect();
        if !self.shows_nodes() {
            return;
        }
        let keys: Vec<ObjectKey> = self.table_rows().map(|row| row.key.clone()).collect();
        for key in keys {
            let meters = self.meters_of(&key);
            self.meters_changed |= self.table.refresh(&key, |row| row.meters = meters);
        }
    }

    fn meters_of(&self, key: &ObjectKey) -> Meters {
        self.node_meters.get(&key.name).copied().unwrap_or_default()
    }

    /// Applies what the fetcher of the open kind sent.
    pub fn apply(&mut self, feed: KindFeed) {
        if self.kind.is_none() {
            return;
        }
        match feed {
            KindFeed::ListStarted => {
                self.buffer = Some(BTreeMap::new());
                if !matches!(self.mode, KindMode::Snapshot { .. } | KindMode::Watching) {
                    self.mode = KindMode::Loading { received: 0 };
                }
                self.header_changed = true;
            }
            KindFeed::Columns {
                columns,
                primary,
                table_format,
            } => {
                if columns != self.columns || primary != self.primary {
                    self.columns = columns;
                    self.primary = primary;
                    self.header_changed = true;
                }
                if table_format != self.table_format {
                    self.table_format = table_format;
                    self.header_changed = true;
                }
            }
            KindFeed::Rows(rows) => self.apply_rows(rows),
            KindFeed::ListDone { mode } => self.finish_list(mode),
            KindFeed::Upsert(row) => self.put(*row),
            KindFeed::Delete(key) => {
                if self.table.remove(&key) {
                    self.rows_changed = true;
                }
            }
            KindFeed::Status(status) => {
                if status != self.status {
                    self.status = status;
                    self.header_changed = true;
                }
            }
        }
    }

    /// Inserts or replaces a row. Another object under the same name (another uid) loses
    /// the check of the one it replaces: the user did not check this one.
    fn put(&mut self, mut row: GenericRow) {
        if self.shows_nodes() {
            row.meters = self.meters_of(&row.key);
        }
        if self.shows(CLAIMS) {
            row.volume = self.volume_of(&row);
        }
        let carried = self.carried_uids.remove(&row.key);
        let held = match self.table.get(&row.key) {
            Some(held) => held.uid.as_deref(),
            None => carried.as_deref(),
        };
        let replaced = matches!((held, row.uid.as_deref()), (Some(held), Some(new))
            if !held.eq_ignore_ascii_case(new));
        let unchecked = replaced && self.table.uncheck(std::slice::from_ref(&row.key));
        if self.table.upsert(row) || unchecked {
            self.rows_changed = true;
        }
    }

    fn apply_rows(&mut self, rows: Vec<GenericRow>) {
        // The first list shows its rows as they come ("12 000 / ~50 000"); a
        // relist replaces the table only at its end.
        let first_list = matches!(self.mode, KindMode::Loading { .. });
        for row in rows {
            if first_list || self.buffer.is_none() {
                self.put(row.clone());
            }
            if let Some(buffer) = &mut self.buffer {
                buffer.insert(row.key.clone(), row);
            }
        }
        if let (Some(buffer), KindMode::Loading { received }) = (&self.buffer, &mut self.mode) {
            *received = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
            self.header_changed = true;
        }
    }

    fn finish_list(&mut self, mode: KindMode) {
        if let Some(buffer) = self.buffer.take() {
            let gone: Vec<ObjectKey> = self
                .table_rows()
                .map(|row| row.key.clone())
                .filter(|key| !buffer.contains_key(key))
                .collect();
            for key in gone {
                self.table.remove(&key);
            }
            for row in buffer.into_values() {
                self.put(row);
            }
            self.rows_changed = true;
        }
        if self.table.settle_checks(&self.scope) {
            self.rows_changed = true;
        }
        self.mode = mode;
        self.status = KindStatus::Ok;
        self.header_changed = true;
    }

    fn table_rows(&self) -> impl Iterator<Item = &GenericRow> {
        self.table.rows_by_key()
    }

    /// Applies a table command of the UI ([`TableId::Resources`]) unless it is stale.
    pub fn handle_command(&mut self, message: &CommandMessage) -> CommandOutcome {
        if is_stale_command(message.generation, self.context_gen, self.view_gen) {
            return CommandOutcome::Stale;
        }
        let outcome = self.table.apply_command(&message.body);
        if outcome == CommandOutcome::Applied {
            self.rows_changed = true;
        }
        outcome
    }

    /// Publishes the view when something changed, at most once per
    /// [`PUBLISH_INTERVAL_MS`] (`force` skips the wait).
    pub fn publish(&mut self, cell: &KindViewCell, now: UnixMillis, force: bool) -> Published {
        if !self.rows_changed && !self.meters_changed && !self.header_changed {
            self.table.note_changes(0, now);
            return Published::default();
        }
        let due = self
            .last_publish_at
            .is_none_or(|last| now - last >= PUBLISH_INTERVAL_MS);
        if !force && !due {
            return Published::default();
        }
        self.view_gen += 1;
        self.table.note_changes(u32::from(self.rows_changed), now);
        let mut table = self.table.snapshot(self.context_gen, self.view_gen);
        table.table = TableId::Resources;
        // The namespaces of every row (the table counts them row by row: no walk).
        let namespaces = table.namespaces.clone();
        cell.publish(KindView {
            kind: self.kind.as_ref().map(|kind| kind.id),
            namespace: self.rows_namespace(),
            columns: self.columns.clone(),
            primary_columns: self.primary,
            table_format: self.table_format,
            mode: self.mode.clone(),
            status: self.status.clone(),
            namespaces,
            views: self
                .kind
                .as_ref()
                .map(|kind| crate::kinds::enricher_for(kind).views(kind).to_vec())
                .unwrap_or_default(),
            table,
        });
        let published = Published {
            rows: self.rows_changed || self.meters_changed,
            header: self.header_changed,
        };
        self.rows_changed = false;
        self.meters_changed = false;
        self.header_changed = false;
        self.last_publish_at = Some(now);
        published
    }

    /// The `view_gen` of the last publish.
    pub fn view_gen(&self) -> u64 {
        self.view_gen
    }
}
