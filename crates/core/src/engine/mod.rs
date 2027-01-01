//! The engine: wires decoders, state, tables, chain and store, and talks to the UI by
//! channels.
//!
//! # What it does
//!
//! An [`Engine`] owns everything of one context: the [`Interner`], the [`State`], the
//! freshness of each (kind, namespace), the two tables, the requested
//! "Why?" chain and the store handle (optional: without it the engine runs in memory
//! only).
//!
//! - **Input.** [`Engine::apply_delta`] decodes the raw object of a delta with the
//!   decoder of its kind and updates the state, the Pod index, the tables, the store batch
//!   and the freshness of the scope. Initial lists are buffered per (kind, namespace)
//!   and replace the previous objects of that scope in one step. UI commands
//!   arrive on a channel ([`Engine::drain_commands`]) or directly
//!   ([`Engine::handle_command`]); a command whose `context_gen` is not the current one,
//!   or that claims a view never published, is ignored.
//! - **Clock.** [`Engine::tick`] is called by the caller with its clock. It recomputes
//!   the requested chain at most every [`crate::chain::RECOMPUTE_INTERVAL_MS`] and only
//!   when one of its own dependencies changed, publishes each table at
//!   most every [`crate::table::PUBLISH_INTERVAL_MS`] (arc-swap [`kd_api::ViewCell`]s
//!   tagged `view_gen`), writes the store every
//!   [`persistence::FLUSH_INTERVAL_MS`], marks silent watches "possibly
//!   stale" after [`watches::STALE_AFTER_MS`] and rebuilds the
//!   ExternalSecret rows whose state depends on time (late syncs).
//! - **Output.** Views are read by the UI from their cells. Events go on a bounded
//!   channel; when it is full, view notifications are merged into
//!   [`kd_api::Event::Resync`] per (kind, namespace) and the newest chain or summary
//!   replaces a pending one, so stale data is never shown as live (see
//!   `outbox`).
//! - **Startup.** [`Engine::load_snapshot`] reads the snapshot first: every scope it
//!   holds is "cache" at the snapshot time. Deltas then make each scope live when its
//!   list completes.
//!
//! # Threads
//!
//! The engine itself is single-threaded and deterministic: no tokio, no network, no
//! thread. The caller drives the clock (`now` everywhere) and feeds deltas, so every
//! test replays exactly. In the app, kd-shell runs it on its own `kd-engine` thread and
//! feeds it the deltas of the watches that a separate tokio I/O thread runs (the live
//! runtime of kd-shell).

mod apply;
mod chain_request;
mod changes_request;
pub(crate) mod decode;
mod detail_events;
mod detail_request;
mod eso_history_request;
mod fleet_request;
mod issues_request;
mod maintenance;
mod outbox;
mod overview_request;
pub mod persistence;
mod relist;
mod usage_request;
mod views;
pub mod watches;

use std::collections::BTreeSet;
use std::path::PathBuf;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use kd_api::charts::{EsoKpis, EsoSegments};
use kd_api::fleet::FleetCell;
use kd_api::resources::{KindListCell, KindViewCell};
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::time::is_due;
use kd_api::usage::UsageCell;
use kd_api::view::TableId;
use kd_api::{
    ChainDocument, Code, Command, CommandMessage, EventMessage, Freshness, Generation, Kind,
    ObjectKey, Params, Scope, UnixMillis, ViewCell,
};
use thiserror::Error;

use crate::decode_meta::RecentEvents;
use crate::model::{Delta, Interner, PodIndex, State};
use crate::resources::ObjectEvents;
use crate::store::{SnapshotStore, StoreError, open_or_recover};
use crate::table::{
    CommandOutcome, command_table, eso_kpis, eso_segments, external_secret_row, pod_row,
};

use self::chain_request::ChainRequest;
use self::detail_request::DetailRequest;
use self::outbox::Outbox;
use self::overview_request::Overview;
use self::persistence::Persistence;
use self::relist::Relists;
use self::views::PublishedTable;
use self::watches::Watches;

pub use self::detail_events::{DETAIL_READ_AGAIN_MS, DETAIL_REST_MS, EventsAsk};
pub use self::detail_request::{deleted_view, same_content};
pub use self::issues_request::WarningList;
pub use self::outbox::MAX_RESYNC_NAMESPACES_PER_KIND;

/// Default capacity of the core to UI event channel.
pub const DEFAULT_EVENT_CAPACITY: usize = 1024;

/// Shortest time between two rebuilds of the ExternalSecret rows, whose sync state
/// depends on time (a sync becomes late with time alone).
pub const ESO_REFRESH_INTERVAL_MS: kd_api::time::DurationMillis = 1_000;

/// The first context generation. Views published before any context (the empty views
/// of [`kd_api::TableSnapshot::empty`]) have generation 0.
pub const FIRST_CONTEXT_GEN: u64 = 1;

/// How to build an engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    /// SQLite file of the partition; `None` runs in memory only.
    pub store_path: Option<PathBuf>,
    /// Capacity of the bounded event channel.
    pub event_capacity: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            store_path: None,
            event_capacity: DEFAULT_EVENT_CAPACITY,
        }
    }
}

/// What the UI keeps: the command sender, the event receiver and the published views.
#[derive(Debug, Clone)]
pub struct UiHandles {
    /// Sends commands to the engine.
    pub commands: Sender<CommandMessage>,
    /// Receives events from the engine.
    pub events: Receiver<EventMessage>,
    /// The published Pods view.
    pub pods: ViewCell<PodRow>,
    /// The published ExternalSecrets view.
    pub external_secrets: ViewCell<ExternalSecretRow>,
    /// The kinds of the generic browser, published by the host.
    pub kinds: KindListCell,
    /// The generic table of the open kind, published by the host.
    pub kind_view: KindViewCell,
    /// The Nodes and the Pods of the Overview, published while the UI wants them.
    pub fleet: FleetCell,
    /// The CPU and memory used, published at each reading.
    pub usage: UsageCell,
}

/// The channels and published views of a host, shared by the successive engines of
/// its context (see [`Engine::with_channels`]). Cheap to clone.
#[derive(Debug, Clone)]
pub struct EngineChannels {
    event_sender: Sender<EventMessage>,
    events: Receiver<EventMessage>,
    command_sender: Sender<CommandMessage>,
    commands: Receiver<CommandMessage>,
    pods: ViewCell<PodRow>,
    external_secrets: ViewCell<ExternalSecretRow>,
    kinds: KindListCell,
    kind_view: KindViewCell,
    fleet: FleetCell,
    usage: UsageCell,
}

impl EngineChannels {
    /// New channels: a bounded event channel of `event_capacity` (at least 1), an
    /// unbounded command channel and two empty views.
    pub fn new(event_capacity: usize) -> Self {
        let (event_sender, events) = bounded(event_capacity.max(1));
        let (command_sender, commands) = unbounded();
        EngineChannels {
            event_sender,
            events,
            command_sender,
            commands,
            pods: ViewCell::new(TableId::Pods),
            external_secrets: ViewCell::new(TableId::ExternalSecrets),
            kinds: KindListCell::default(),
            kind_view: KindViewCell::default(),
            fleet: FleetCell::default(),
            usage: UsageCell::default(),
        }
    }

    /// The cell of the kinds of the generic browser (the host publishes into it).
    pub fn kind_list(&self) -> KindListCell {
        self.kinds.clone()
    }

    /// The cell of the generic table (the host publishes into it).
    pub fn kind_view(&self) -> KindViewCell {
        self.kind_view.clone()
    }

    /// The handles the UI keeps.
    pub fn ui_handles(&self) -> UiHandles {
        UiHandles {
            commands: self.command_sender.clone(),
            events: self.events.clone(),
            pods: self.pods.clone(),
            external_secrets: self.external_secrets.clone(),
            kinds: self.kinds.clone(),
            kind_view: self.kind_view.clone(),
            fleet: self.fleet.clone(),
            usage: self.usage.clone(),
        }
    }

    /// Sends an event that does not come from an engine (the live host's connection
    /// events) if the bounded channel has room; never blocks. Returns whether it was
    /// sent. A caller that drops an event must keep its content elsewhere (the live
    /// host keeps the whole connection status in its host status).
    pub fn try_send_event(&self, message: EventMessage) -> bool {
        self.event_sender.try_send(message).is_ok()
    }

    /// Number of events waiting in the channel, not yet read by the UI (a host sends
    /// its log lines only while the channel is almost empty).
    pub fn events_waiting(&self) -> usize {
        self.event_sender.len()
    }

    /// Like [`EngineChannels::try_send_event`], but a full channel hands the message
    /// back (`Some`), so that the caller keeps it for a later try (the detail and log
    /// events of a host). A channel whose UI side is gone drops it (`None`).
    pub fn try_send_or_keep(&self, message: EventMessage) -> Option<EventMessage> {
        match self.event_sender.try_send(message) {
            Ok(()) | Err(crossbeam_channel::TrySendError::Disconnected(_)) => None,
            Err(crossbeam_channel::TrySendError::Full(message)) => Some(message),
        }
    }
}

/// An engine failure.
#[derive(Debug, Error)]
pub enum EngineError {
    /// Not even a memory store could be opened.
    #[error("store failure")]
    Store(#[from] StoreError),
}

/// What applying one delta did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// An object was inserted or replaced.
    Upserted,
    /// An object was removed.
    Removed,
    /// The object could not be decoded; it is counted as undecoded.
    Undecoded,
    /// The object belongs to an initial list in progress: it is buffered until the list
    /// completes.
    Buffered,
    /// Only the freshness of the scope changed (list completed, heartbeat, error).
    FreshnessChanged,
    /// Nothing changed (a heartbeat of a live watch, a deletion of an unknown object, a
    /// delta of a stopped watch or of a kind that is never watched).
    Ignored,
}

/// The engine of one context.
#[derive(Debug)]
pub struct Engine {
    interner: Interner,
    state: State,
    /// Increases each time the state changes.
    state_revision: u64,
    /// The single gate of [`State::events`] (dedupe and caps).
    recent_events: RecentEvents,
    /// The Pods by node, service account and claim (generic browser).
    pod_index: PodIndex,
    watches: Watches,
    relists: Relists,
    /// The Warning Events held that their list in progress did not give yet
    /// ([`Engine::note_warnings`]).
    unlisted_warnings: BTreeSet<ObjectKey>,
    pods: PublishedTable<PodRow>,
    external_secrets: PublishedTable<ExternalSecretRow>,
    /// The ESO KPIs and segments must be computed again.
    eso_summary_dirty: bool,
    /// The last ESO summary sent.
    eso_summary: Option<(EsoKpis, EsoSegments)>,
    last_eso_refresh_at: Option<UnixMillis>,
    chain: Option<ChainRequest>,
    /// The detail the UI opened.
    detail: Option<DetailRequest>,
    /// How many times the Events of a detail were asked for.
    event_reads: u64,
    /// The overview sampler and the UI subscription.
    overview: Overview,
    /// The 24 h history of the ExternalSecrets.
    eso_history: eso_history_request::EsoHistoryState,
    /// The issue list and its subscription.
    issues: issues_request::Issues,
    /// What changed, and its subscription.
    changes: changes_request::Changes,
    /// The Nodes and the Pods of the Overview.
    fleet: fleet_request::Fleet,
    /// The CPU and memory used.
    usage: usage_request::UsageRequest,
    persistence: Persistence,
    /// The journal purge and the WAL checkpoints of the store.
    maintenance: maintenance::Maintenance,
    context_gen: u64,
    /// The last `view_gen` given to a published view (shared by both tables, so it also
    /// strictly increases for each table).
    view_gen: u64,
    outbox: Outbox,
    commands: Receiver<CommandMessage>,
}

impl Engine {
    /// Builds an engine and the handles the UI keeps.
    ///
    /// With a `store_path`, the store is opened with [`open_or_recover`]: a corrupt file
    /// is renamed and rebuilt, and a store that cannot be used leaves the engine in
    /// memory only; either case queues a notice. `now` names a corrupt copy. Fails only
    /// when not even a memory store can be opened.
    pub fn new(config: EngineConfig, now: UnixMillis) -> Result<(Engine, UiHandles), EngineError> {
        let channels = EngineChannels::new(config.event_capacity);
        let engine = Engine::with_channels(config, &channels, FIRST_CONTEXT_GEN, now)?;
        Ok((engine, channels.ui_handles()))
    }

    /// Builds an engine on channels and views that already exist, with the context
    /// generation `context_gen`.
    ///
    /// The live host uses it to replace the engine of a context (another partition
    /// after the identity check, a restart) while the UI keeps the same handles: the
    /// new engine publishes into the same [`ViewCell`]s and event channel, with a newer
    /// `context_gen`, so the UI drops every message of the previous engine.
    /// `config.event_capacity` is not used (the channel already exists). The store is
    /// opened as in [`Engine::new`].
    pub fn with_channels(
        config: EngineConfig,
        channels: &EngineChannels,
        context_gen: u64,
        now: UnixMillis,
    ) -> Result<Engine, EngineError> {
        let (mut store, notice) = open_store(config.store_path.as_ref(), now)?;
        let overview = Overview::new(store.as_ref(), now);
        let eso_history = eso_history_request::EsoHistoryState::new(store.as_ref(), now);
        let changes = changes_request::Changes::new(store.as_mut(), now);
        let mut engine = Engine {
            interner: Interner::new(),
            state: State::new(),
            state_revision: 0,
            recent_events: RecentEvents::new(),
            pod_index: PodIndex::new(),
            watches: Watches::new(),
            relists: Relists::new(),
            unlisted_warnings: BTreeSet::new(),
            pods: PublishedTable::new(TableId::Pods, Kind::Pod, channels.pods.clone()),
            external_secrets: PublishedTable::new(
                TableId::ExternalSecrets,
                Kind::ExternalSecret,
                channels.external_secrets.clone(),
            ),
            eso_summary_dirty: true,
            eso_summary: None,
            last_eso_refresh_at: None,
            chain: None,
            detail: None,
            event_reads: 0,
            overview,
            eso_history,
            issues: issues_request::Issues::new(now),
            changes,
            fleet: fleet_request::Fleet::new(channels.fleet.clone()),
            usage: usage_request::UsageRequest::new(channels.usage.clone()),
            persistence: Persistence::new(store),
            maintenance: maintenance::Maintenance::new(now),
            context_gen: context_gen.max(FIRST_CONTEXT_GEN),
            view_gen: 0,
            outbox: Outbox::new(channels.event_sender.clone()),
            commands: channels.commands.clone(),
        };
        if let Some(notice) = notice {
            engine.send_notice(notice.code, notice.params);
        }
        Ok(engine)
    }

    /// Loads the snapshot of the store (the first display reads only this) and
    /// publishes. Every scope of the snapshot is "cache" at the snapshot time. Call it
    /// once, before the first delta: it replaces the state.
    ///
    /// A snapshot that cannot be read is treated as corrupt: the file is renamed and
    /// rebuilt empty, with a notice. Without a store, this only
    /// publishes the empty views.
    pub fn load_snapshot(&mut self, now: UnixMillis) -> Result<(), EngineError> {
        let loaded = self.persistence.load();
        if let Some(Ok(loaded)) = loaded {
            self.install_state(loaded.state, now);
        } else {
            // No Pod of the previous engine is known here.
            self.fleet.tracker.keep_only(std::iter::empty());
            if loaded.is_some() {
                self.rebuild_store(now)?;
            }
        }
        self.publish(now);
        Ok(())
    }

    /// Applies recorded deltas in `seq` order, each at its own `at_ms` (never going back
    /// in time), with a [`Engine::tick`] after each, then publishes.
    pub fn replay(&mut self, deltas: &[Delta]) {
        let mut ordered: Vec<&Delta> = deltas.iter().collect();
        ordered.sort_by_key(|delta| delta.seq);
        let mut now: Option<UnixMillis> = None;
        for delta in ordered {
            let at = now.map_or(delta.at_ms, |previous| previous.max(delta.at_ms));
            self.apply_delta(delta, at);
            self.tick(at);
            now = Some(at);
        }
        if let Some(at) = now {
            self.publish(at);
        }
    }

    /// Handles one UI command.
    ///
    /// A command whose `context_gen` is not the current one, or a table command whose
    /// `view_gen` is newer than the last view published, is stale and ignored
    /// ([`CommandOutcome::Stale`], [`crate::table::is_stale_message`]), except
    /// [`Command::CloseDetail`]: stopping is always safe, and a detail closed just
    /// before an engine rebuild must not stay open. An action stamped with a view of the
    /// generic browser (its own counter) is not stale for that.
    /// A table command is published at the next tick; [`Command::RequestChain`] makes
    /// the chain of its start computed at the next tick, then kept up to date.
    pub fn handle_command(&mut self, message: &CommandMessage) -> CommandOutcome {
        if message.body == Command::CloseDetail {
            self.detail = None;
            self.outbox.clear_detail();
            return CommandOutcome::Applied;
        }
        if message.body == Command::UnsubscribeOverview {
            self.unsubscribe_overview();
            return CommandOutcome::Applied;
        }
        if message.body == Command::UnsubscribeIssues {
            self.unsubscribe_issues();
            return CommandOutcome::Applied;
        }
        if message.body == Command::UnsubscribeChanges {
            self.unsubscribe_changes();
            return CommandOutcome::Applied;
        }
        if crate::table::is_stale_message(message, self.context_gen, self.view_gen) {
            return CommandOutcome::Stale;
        }
        match &message.body {
            Command::RequestChain { start } => {
                self.request_chain(start);
                return CommandOutcome::Applied;
            }
            Command::SubscribeOverview { range } => {
                self.subscribe_overview(*range);
                return CommandOutcome::Applied;
            }
            Command::SubscribeIssues => {
                self.subscribe_issues();
                return CommandOutcome::Applied;
            }
            Command::SubscribeChanges { query } => {
                self.subscribe_changes(query);
                return CommandOutcome::Applied;
            }
            Command::OpenDetail { key } => {
                self.open_detail(key);
                return CommandOutcome::Applied;
            }
            _ => {}
        }
        match command_table(&message.body) {
            Some(TableId::Pods) => apply_table_command(&mut self.pods, &message.body),
            Some(TableId::ExternalSecrets) => {
                apply_table_command(&mut self.external_secrets, &message.body)
            }
            // The generic table belongs to the host (kd-shell), not to the engine.
            Some(TableId::Resources) | None => CommandOutcome::OtherTable,
        }
    }

    /// Asks for the chain of `start`. The same start again keeps its history (the
    /// "Conclusion updated at" time) and is computed again at the next tick.
    fn request_chain(&mut self, start: &ObjectKey) {
        match self.chain.as_mut() {
            Some(chain) if chain.start() == start => chain.refresh(),
            _ => self.chain = Some(ChainRequest::new(start.clone())),
        }
    }

    /// Opens the detail of `key`. The same object again sends its view again
    /// at the next tick.
    fn open_detail(&mut self, key: &ObjectKey) {
        match self.detail.as_mut() {
            Some(detail) if detail.key() == key => detail.refresh(),
            _ => {
                self.outbox.clear_detail();
                self.detail = Some(DetailRequest::new(key.clone()));
            }
        }
    }

    /// The rows checked in `table` for a group action: in the order of the list, then the
    /// hidden ones by key. Always empty for [`TableId::Resources`], which belongs to the
    /// host.
    pub fn checked(&self, table: TableId) -> Vec<ObjectKey> {
        match table {
            TableId::Pods => self.pods.checked(),
            TableId::ExternalSecrets => self.external_secrets.checked(),
            TableId::Resources => Vec::new(),
        }
    }

    /// Unchecks these rows of `table`: their group action was accepted. Published at the
    /// next tick.
    pub fn uncheck(&mut self, table: TableId, keys: &[ObjectKey]) {
        match table {
            TableId::Pods => self.pods.uncheck(keys),
            TableId::ExternalSecrets => self.external_secrets.uncheck(keys),
            TableId::Resources => {}
        }
    }

    /// The object of the open detail, if any.
    pub fn detail_key(&self) -> Option<&ObjectKey> {
        self.detail.as_ref().map(DetailRequest::key)
    }

    /// The Events of the open detail to read now, if any: the host asks while it can read the
    /// cluster, and answers with [`Engine::apply_detail_events`].
    pub fn detail_events_to_read(&mut self, now: UnixMillis) -> Option<EventsAsk> {
        let number = self.event_reads + 1;
        let (uid, namespace) = (self.detail.as_mut()?).events_to_read(&self.state, number, now)?;
        self.event_reads = number;
        Some(EventsAsk {
            context_gen: self.context_gen,
            number,
            uid,
            namespace,
        })
    }

    /// The Events `ask` asked for; dropped when they are those of another engine or of a detail
    /// that is closed.
    pub fn apply_detail_events(&mut self, ask: &EventsAsk, read: ObjectEvents) {
        if ask.context_gen == self.context_gen
            && let Some(detail) = self.detail.as_mut()
        {
            detail.note_events_read(ask.number, read);
        }
    }

    /// The session ended: the Events asked for will not come, and are asked for again.
    pub fn detail_events_lost(&mut self) {
        if let Some(detail) = self.detail.as_mut() {
            detail.events_lost();
        }
    }

    /// Handles every command waiting in the channel.
    pub fn drain_commands(&mut self) {
        while let Ok(message) = self.commands.try_recv() {
            self.handle_command(&message);
        }
    }

    /// Drives the engine at `now`: commands, watch liveness, time-dependent rows, chain
    /// recompute, view publication, store writes and pending events, each at its own
    /// pace.
    pub fn tick(&mut self, now: UnixMillis) {
        self.drain_commands();
        self.mark_silent_watches(now);
        self.refresh_external_secret_rows(now);
        self.recompute_chain(now);
        self.recompute_detail(now);
        self.publish_views(now, false);
        self.flush_store(now, false);
        self.maintain_store(now);
        self.tick_events_answered(now);
        // Before the summary, which says what was read.
        self.tick_issues(now);
        self.tick_overview(now);
        self.tick_eso_history(now);
        self.tick_changes(now);
        self.tick_fleet(now);
        self.outbox.flush(self.generation());
    }

    /// Publishes every table that changed and the ESO summary now, without waiting for
    /// their intervals, and writes the store (the overview readings too).
    pub fn publish(&mut self, now: UnixMillis) {
        self.publish_views(now, true);
        self.flush_store(now, true);
        self.flush_overview();
        self.write_changes(true, now);
        self.outbox.flush(self.generation());
    }

    /// Marks every live scope "possibly stale", dated by its last proof of life: the
    /// system woke up or the wall clock jumped. The next proof
    /// of life of each watch makes it live again. The overview counts nothing of the gap
    /// (restarts, Warning Events), does not record the open minute, and only caps its
    /// history for a while (see [`crate::overview::Sampler::note_wake`]).
    pub fn note_wake(&mut self, now: UnixMillis) {
        self.overview.sampler.note_wake(now);
        self.watches.note_wake(now);
        let live: Vec<Scope> = self
            .state
            .freshness
            .iter()
            .filter(|(_, freshness)| freshness.is_live())
            .map(|(scope, _)| scope.clone())
            .collect();
        for scope in live {
            let last_proof = self.watches.last_proof(&scope).unwrap_or(now);
            self.set_scope_freshness(&scope, Freshness::PossiblyStale { last_proof });
        }
    }

    /// The current state (tests, diagnostics).
    pub fn state(&self) -> &State {
        &self.state
    }

    /// A number that increases each time an object of the state, or the freshness of a scope,
    /// changes.
    pub fn state_revision(&self) -> u64 {
        self.state_revision
    }

    /// The Pods of the state by node, service account and PersistentVolumeClaim (the
    /// relations of the generic browser).
    pub fn pod_index(&self) -> &PodIndex {
        &self.pod_index
    }

    /// Every row of the Pods table in key order, before the filter and the namespace
    /// the UI set (the command palette of the host indexes them).
    pub fn pod_table_rows(&self) -> impl Iterator<Item = &PodRow> {
        self.pods.rows()
    }

    /// Every row of the ExternalSecrets table in key order, before the filter and the
    /// namespace the UI set.
    pub fn external_secret_table_rows(&self) -> impl Iterator<Item = &ExternalSecretRow> {
        self.external_secrets.rows()
    }

    /// The current context generation.
    pub fn context_gen(&self) -> u64 {
        self.context_gen
    }

    /// The last `view_gen` given to a published view.
    pub fn view_gen(&self) -> u64 {
        self.view_gen
    }

    /// The generations of the current context and of the last published view.
    pub fn generation(&self) -> Generation {
        Generation {
            context_gen: self.context_gen,
            view_gen: self.view_gen,
        }
    }

    /// The last chain computed for the requested start, if any.
    pub fn chain_document(&self) -> Option<&ChainDocument> {
        self.chain.as_ref().and_then(ChainRequest::document)
    }

    /// Number of objects received so far by the initial list of `scope`, `None` when no
    /// list is in progress (the "resynchronizing 12,000 / ~50,000" header).
    pub fn list_progress(&self, scope: &Scope) -> Option<usize> {
        self.relists.received(scope)
    }

    /// The store, `None` in memory-only mode.
    pub fn store(&self) -> Option<&SnapshotStore> {
        self.persistence.store()
    }

    /// Number of store changes waiting for the next write.
    pub fn pending_store_changes(&self) -> usize {
        self.persistence.pending()
    }

    /// How many times the event channel was found full.
    pub fn channel_overflows(&self) -> u64 {
        self.outbox.overflows()
    }

    /// Whether events wait for room in the channel (Resyncs, notices, the latest chain
    /// or summary). They are sent at the next tick that finds room.
    pub fn has_pending_events(&self) -> bool {
        self.outbox.has_pending()
    }

    /// Queues a notice for the UI.
    fn send_notice(&mut self, code: Code, params: Params) {
        let generation = self.generation();
        self.outbox.send_notice(generation, code, params);
    }

    /// Replaces the state with a loaded one and rebuilds what derives from it.
    fn install_state(&mut self, state: State, now: UnixMillis) {
        self.state = state;
        self.state_revision += 1;
        for key in self.recent_events.rebuild(&mut self.state) {
            self.persistence.delete(&key);
        }
        self.pod_index = PodIndex::from_state(&self.state);
        self.overview.sampler.clear_baselines();
        self.fleet.tracker.keep_only(self.state.pods.keys());
        for (key, pod) in &self.state.pods {
            let row = pod_row(key, pod);
            self.overview.sampler.pods_mut().load(key, pod, &row);
            self.fleet.tracker.observe(&self.state, key, pod, &row, now);
            self.changes.recorder.restore_pod(key, pod, now);
            // The first rows of the table: none is checked yet.
            self.pods.upsert(row, &scope_of(key), false);
        }
        for (key, external_secret) in &self.state.external_secrets {
            let row = external_secret_row(key, external_secret, now);
            self.external_secrets.upsert(row, &scope_of(key), false);
        }
        let scopes: Vec<Scope> = self.state.freshness.keys().cloned().collect();
        for scope in &scopes {
            self.note_scope_change(scope);
        }
        self.eso_summary_dirty = true;
        self.eso_history.touch();
        self.issues.tracker.note_all();
        self.last_eso_refresh_at = Some(now);
        if let Some(chain) = &self.chain {
            self.chain = Some(ChainRequest::new(chain.start().clone()));
        }
        if let Some(detail) = self.detail.as_mut() {
            detail.refresh();
        }
    }

    /// The store was found damaged after it opened (a `quick_check` run by the shell on
    /// another thread, a purge step, a save): renames its file, opens a new empty one at the same
    /// path with a notice, and writes the current state and what changed into
    /// it at once (as the app closes, no other save comes), so the next start still shows
    /// them. The overview history of the damaged file is lost.
    pub fn store_damaged(&mut self, now: UnixMillis) {
        if let Err(error) = self.rebuild_store(now) {
            tracing::warn!(error = %error, "damaged store not rebuilt");
            return;
        }
        let Some(store) = self.persistence.store_mut() else {
            return;
        };
        let writes = self.changes.recorder.take_writes(true);
        let saved = store
            .save_state(&self.state, now)
            .and_then(|()| store.write_changes(&writes));
        if let Err(error) = saved {
            self.changes.recorder.put_back(&writes);
            tracing::warn!(
                code = error.code().as_str(),
                "state not written to the rebuilt store"
            );
        }
    }

    /// Runs the store upkeep that is due (journal purge, WAL checkpoint). A damaged file
    /// is rebuilt; another failure is only logged, the next step tries again.
    fn maintain_store(&mut self, now: UnixMillis) {
        let clock_trusted = !self.overview.sampler.in_grace(now);
        let Some(store) = self.persistence.store_mut() else {
            return;
        };
        match self.maintenance.tick(store, now, clock_trusted) {
            Ok(Some(purge)) if purge.deleted() > 0 => tracing::debug!(
                by_age = purge.by_age,
                by_size = purge.by_size,
                "journal purged"
            ),
            Ok(_) => {}
            Err(StoreError::Corrupt) => self.store_damaged(now),
            Err(error) => tracing::warn!(code = error.code().as_str(), "store upkeep failed"),
        }
    }

    /// Renames a store whose snapshot cannot be read and opens a new empty one.
    fn rebuild_store(&mut self, now: UnixMillis) -> Result<(), EngineError> {
        let Some(store) = self.persistence.take_store() else {
            return Ok(());
        };
        let opened = store.rebuild_after_corruption(now)?;
        self.persistence.set_store(opened.store);
        self.changes.recorder.write_again();
        if let Some(notice) = opened.notice {
            self.send_notice(notice.code, notice.params);
        }
        Ok(())
    }

    /// Makes silent watches "possibly stale".
    fn mark_silent_watches(&mut self, now: UnixMillis) {
        for (scope, last_proof) in self.watches.silent_at(now) {
            if self
                .state
                .freshness
                .get(&scope)
                .is_some_and(Freshness::is_live)
            {
                self.set_scope_freshness(&scope, Freshness::PossiblyStale { last_proof });
            }
        }
    }

    /// Rebuilds the ExternalSecret rows at most every [`ESO_REFRESH_INTERVAL_MS`]: a sync
    /// becomes late with time alone.
    fn refresh_external_secret_rows(&mut self, now: UnixMillis) {
        if !is_due(self.last_eso_refresh_at, now, ESO_REFRESH_INTERVAL_MS) {
            return;
        }
        self.last_eso_refresh_at = Some(now);
        for (key, external_secret) in &self.state.external_secrets {
            let row = external_secret_row(key, external_secret, now);
            // The same object, whose state depends on the time.
            if self.external_secrets.upsert(row, &scope_of(key), false) {
                if let Some(chain) = self.chain.as_mut() {
                    chain.note_object_change(key);
                }
                if let Some(detail) = self.detail.as_mut() {
                    detail.note_object_change(key);
                }
            }
        }
        self.eso_summary_dirty = true;
    }

    /// Recomputes the requested chain when its throttle allows it, and sends it.
    fn recompute_chain(&mut self, now: UnixMillis) {
        let Some(chain) = self.chain.as_mut() else {
            return;
        };
        let Some(document) = chain.recompute(&self.state, now) else {
            return;
        };
        let document = document.clone();
        let generation = self.generation();
        self.outbox.send_chain(generation, document);
    }

    /// Recomputes the open detail when its throttle allows it, and sends it when it
    /// changed.
    fn recompute_detail(&mut self, now: UnixMillis) {
        let Some(detail) = self.detail.as_mut() else {
            return;
        };
        let Some(view) = detail.recompute(&self.state, now) else {
            return;
        };
        let generation = self.generation();
        self.outbox.send_detail(generation, view);
    }

    /// Publishes the tables that are due (`force`: every changed table), then the ESO
    /// summary when it changed.
    fn publish_views(&mut self, now: UnixMillis, force: bool) {
        if self.pods.is_due(now, force) {
            self.view_gen += 1;
            let scopes = self
                .pods
                .publish(&self.state, self.context_gen, self.view_gen, now);
            let generation = self.generation();
            self.outbox.send_view(generation, TableId::Pods, scopes);
        }
        if self.external_secrets.is_due(now, force) {
            self.view_gen += 1;
            let scopes =
                self.external_secrets
                    .publish(&self.state, self.context_gen, self.view_gen, now);
            let generation = self.generation();
            self.outbox
                .send_view(generation, TableId::ExternalSecrets, scopes);
        }
        self.publish_eso_summary(now);
    }

    /// Sends the ESO KPIs and segments when they changed.
    fn publish_eso_summary(&mut self, now: UnixMillis) {
        if !self.eso_summary_dirty {
            return;
        }
        self.eso_summary_dirty = false;
        let summary = (eso_kpis(&self.state, now), eso_segments(&self.state, now));
        if self.eso_summary.as_ref() == Some(&summary) {
            return;
        }
        self.eso_summary = Some(summary.clone());
        let generation = self.generation();
        let (kpis, segments) = summary;
        self.outbox.send_summary(generation, kpis, segments);
    }

    /// Writes the store batch when due. A damaged file is rebuilt; another failure leaves
    /// the engine in memory only, with a notice.
    fn flush_store(&mut self, now: UnixMillis, force: bool) {
        match self.persistence.flush_due(now, force) {
            Ok(()) => {}
            Err(StoreError::Corrupt) => self.store_damaged(now),
            Err(error) => {
                let mut params = Params::new();
                params.insert(kd_api::codes::param::AT.to_string(), now.to_string());
                self.send_notice(error.code(), params);
            }
        }
    }
}

/// Opens the store of `path`, or none in memory-only mode, with the notice to show.
fn open_store(
    path: Option<&PathBuf>,
    now: UnixMillis,
) -> Result<(Option<SnapshotStore>, Option<crate::store::StoreNotice>), EngineError> {
    let Some(path) = path else {
        return Ok((None, None));
    };
    let opened = open_or_recover(path, now)?;
    Ok((Some(opened.store), opened.notice))
}

/// Applies a command to one table; a change is published at the next tick.
fn apply_table_command<R: crate::table::TableRow>(
    table: &mut PublishedTable<R>,
    command: &Command,
) -> CommandOutcome {
    let outcome = table.table_mut().apply_command(command);
    if outcome == CommandOutcome::Applied {
        table.note_command_change();
    }
    outcome
}

/// The source scope of an object: its kind and namespace.
fn scope_of(key: &ObjectKey) -> Scope {
    Scope {
        kind: key.kind,
        namespace: key.namespace.clone(),
    }
}
