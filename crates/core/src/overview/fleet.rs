//! The Nodes and the Pods of the Overview, counted: which Node stands on which seat of the
//! cabinets, what its Pods are and ask for, and which Pods fail or wait
//! ([`kd_api::fleet`] is the data the UI reads).
//!
//! The [`FleetTracker`] belongs to the engine and follows its Pods delta by delta, as the
//! counters do ([`super::PodTracker`]), with the same class for each Pod: the cabinets never
//! show a failure the counters do not have. It has no clock and sends nothing.
//!
//! - **Counts.** What a Pod added to every count is kept ([`Spot`]) and taken back whole
//!   before its new state is added, so that a Pod is never counted twice nor left behind.
//! - **Seats.** They are given once ([`FleetTracker::tick`]), when the Nodes reading
//!   answered (or the host is offline) and the Pods are known. A Node then keeps its seat
//!   while it exists, a new one takes the first blank of its zone, and one that leaves
//!   gives a blank panel, which is still its own if it comes back before another took it.
//!   A zone without a blank gets a cabinet: a new epoch.
//! - **Nodes nobody may list.** They are the Nodes the visible Pods run on. They have no
//!   zone, no capacity and no state, and nothing is ever called free.
//! - **Cost.** One Pod that changes is a few lookups and, when a number of its Node
//!   changed, a new copy of that Node alone: the others are shared with the last snapshot
//!   ([`Arc`]). The Pods are never walked in full, but to forget those another state does
//!   not hold.
//! - **Names.** Those of the Nodes, the zones and the namespaces. No Pod, no owner and no
//!   Secret is named here.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use kd_api::fleet::{
    Cabinet, FLEET_INTERVAL_MS, FLEET_MAX_NODES, FleetNamespace, FleetNode, FleetPlan,
    FleetSnapshot, FleetZone, NodeAllocatable, NodeRequests, NodeSource, NodesUnread, PodCoverage,
    PodTrouble, Seat, Unwell, cabinet_size, cabinets_of, fill_of, plan_of,
};
use kd_api::issues::IssueReason;
use kd_api::overview::PodCounts;
use kd_api::rows::PodRow;
use kd_api::time::{DurationMillis, is_due};
use kd_api::usage::{Meter, Meters};
use kd_api::{ObjectKey, UnixMillis};

use super::pods::{PodClass, key_hash, pod_class};
use super::probe::{NodeRow, ProbeOutcome, ProbeResult, ProbeValue};
use crate::issues::{not_ready_since, pod_problem};
use crate::model::pod::{PodPhase, PodRequests};
use crate::model::{Pod, State};

/// Shortest time between an epoch and the one a missing seat makes.
const GROWTH_INTERVAL_MS: DurationMillis = 5_000;

/// Longest wait for the Pods once the Nodes answered: a huge first list is then counted as
/// it arrives.
const PODS_WAIT_MS: DurationMillis = 15_000;

/// The namespace index of a Pod whose namespace has none ([`FleetTracker::namespace_index`]).
const NO_NAMESPACE: u16 = u16::MAX;

/// The next epoch. One counter for the process: two hosts never give the same one, so what
/// belongs to the previous context is recognised.
static NEXT_EPOCH: AtomicU32 = AtomicU32::new(1);

/// What the engine holds of the Pods it watches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PodList {
    /// Nothing yet.
    #[default]
    Missing,
    /// Those of the local cache, or of some namespaces.
    Partial,
    /// Every Pod of the cluster, listed in this session.
    Complete,
}

/// How much is known of the CPU and memory of the Nodes ([`FleetTracker::rooms`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum RoomsKnown {
    /// The Nodes are not read.
    #[default]
    Nothing,
    /// What each offers.
    Offers,
    /// What its Pods ask for too: they are all known.
    Whole,
}

/// The index of a Node in [`FleetTracker::nodes`].
type NodeId = u32;

/// The cabinets of each zone, with the Nodes on their seats. The Nodes without a zone
/// come first (an empty name).
type Layout = BTreeMap<Arc<str>, Vec<Vec<Option<NodeId>>>>;

/// What a Pod asks of its Node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// It ended (phase `Failed`): the scheduler no longer counts it.
    Ended,
    /// Nothing.
    Nothing,
    /// So much.
    Some(PodRequests),
}

/// A Pod as it was counted: what is taken back when it changes or goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spot {
    namespace: u16,
    /// `None` for a Pod that is well.
    trouble: Option<PodTrouble>,
    since: Option<UnixMillis>,
    node: Option<NodeId>,
    asks: Asks,
}

impl Spot {
    /// Its rank among the Pods that fail or wait: unknown starts first.
    fn rank(&self, hash: u64) -> (UnixMillis, u64) {
        (self.since.unwrap_or(UnixMillis::MIN), hash)
    }
}

/// What the Nodes reading said of a Node.
#[derive(Debug, Clone)]
struct Listed {
    /// The reading that named it last.
    turn: u32,
    ready: bool,
    cordoned: bool,
    not_ready_since: Option<UnixMillis>,
    /// `None` until a full turn read them: its zone is not known.
    facts: Option<Facts>,
}

#[derive(Debug, Clone)]
struct Facts {
    /// Empty: no zone.
    zone: Arc<str>,
    created_at: Option<UnixMillis>,
    allocatable: NodeAllocatable,
}

/// A Node, read or only named by its Pods.
#[derive(Debug, Clone)]
struct NodeEntry {
    name: Arc<str>,
    listed: Option<Listed>,
    /// A reading came after its Pods and did not name it.
    absent: bool,
    seat: Option<Seat>,
    pods: u32,
    failing: u32,
    cpu_milli: u64,
    memory_mib: u64,
    without_request: u32,
    /// Of its Pods, those that ended ([`Asks::Ended`]).
    ended: u32,
    /// The namespaces of its Pods with their number of Pods here, sorted: a Node has few.
    namespaces: Vec<(u16, u32)>,
}

impl NodeEntry {
    fn new(name: Arc<str>) -> Self {
        NodeEntry {
            name,
            listed: None,
            absent: false,
            seat: None,
            pods: 0,
            failing: 0,
            cpu_milli: 0,
            memory_mib: 0,
            without_request: 0,
            ended: 0,
            namespaces: Vec::new(),
        }
    }

    fn facts(&self) -> Option<&Facts> {
        self.listed.as_ref()?.facts.as_ref()
    }

    /// Its zone, its creation and its name: the order of the seats.
    fn order(&self) -> (Arc<str>, Option<UnixMillis>, Arc<str>) {
        let facts = self.facts();
        (
            facts
                .map(|facts| Arc::clone(&facts.zone))
                .unwrap_or_default(),
            facts.and_then(|facts| facts.created_at),
            Arc::clone(&self.name),
        )
    }

    /// Adds a Pod to the numbers of its Node, or takes it out.
    fn tally(&mut self, spot: &Spot, add: bool) {
        step(&mut self.pods, add);
        if spot.trouble.is_some_and(PodTrouble::is_failing) {
            step(&mut self.failing, add);
        }
        match spot.asks {
            Asks::Ended => step(&mut self.ended, add),
            Asks::Nothing => step(&mut self.without_request, add),
            Asks::Some(requests) => {
                let (cpu, memory) = (requests.cpu_milli.into(), requests.memory_mib.into());
                if add {
                    self.cpu_milli += cpu;
                    self.memory_mib += memory;
                } else {
                    self.cpu_milli = self.cpu_milli.saturating_sub(cpu);
                    self.memory_mib = self.memory_mib.saturating_sub(memory);
                }
            }
        }
        if spot.namespace == NO_NAMESPACE {
            return;
        }
        let found = (self.namespaces).binary_search_by_key(&spot.namespace, |(index, _)| *index);
        match found {
            Ok(at) => {
                step(&mut self.namespaces[at].1, add);
                if self.namespaces[at].1 == 0 {
                    self.namespaces.remove(at);
                }
            }
            Err(at) if add => self.namespaces.insert(at, (spot.namespace, 1)),
            Err(_) => {}
        }
    }
}

/// The seats of the Nodes and the counts of the Pods.
#[derive(Debug, Default)]
pub struct FleetTracker {
    /// Every Pod but the Succeeded ones, by the hash of its namespace and name.
    pods: HashMap<u64, Spot>,
    nodes: Vec<Option<NodeEntry>>,
    free_nodes: Vec<NodeId>,
    node_ids: HashMap<Arc<str>, NodeId>,
    /// `total` is the number of Pods that use the slot.
    namespaces: Vec<FleetNamespace>,
    namespace_ids: HashMap<Arc<str>, u16>,
    free_namespaces: Vec<u16>,
    /// The Pods that fail or wait, by [`Spot::rank`].
    unwell: BTreeSet<(UnixMillis, u64)>,

    source: NodeSource,
    coverage: PodCoverage,
    pod_list: PodList,
    offline: bool,
    /// When the Nodes reading answered first.
    answered_at: Option<UnixMillis>,
    /// Readings applied.
    turn: u32,

    epoch: u32,
    revision: u32,
    /// When the epoch began.
    placed_at: UnixMillis,
    /// The seats were given before the Pods were known.
    placed_blind: bool,
    plan: FleetPlan,
    zones: Vec<Arc<str>>,
    cabinets: Vec<Cabinet>,
    occupants: Vec<Option<NodeId>>,
    /// The name of the Node that left each seat last, in this epoch.
    left: Vec<Option<Arc<str>>>,
    /// Shared with the last snapshot: a Node is made again when one of its numbers changes.
    seats: Vec<Option<Arc<FleetNode>>>,
    /// Every seat must be given again.
    start_over: bool,
    /// The Nodes that stand, or could, may have changed.
    nodes_changed: bool,
    /// Nodes that stand or could.
    roster: usize,
    /// One of them finds no blank.
    crowded: bool,

    /// Something changed since the last snapshot.
    dirty: bool,
    /// A Pod that fails or waits changed, or the seat of its Node.
    unwell_changed: bool,
    shared_unwell: Arc<[Unwell]>,
    counts: PodCounts,
    published_at: Option<UnixMillis>,
    was_wanted: bool,
}

/// What is wrong with a Pod of this class; `None` for one that is well.
fn trouble_of(class: PodClass) -> Option<PodTrouble> {
    match class {
        PodClass::CrashLoopBackOff => Some(PodTrouble::CrashLoop),
        PodClass::ImagePullBackOff => Some(PodTrouble::ImagePull),
        PodClass::Failed => Some(PodTrouble::OtherFailure),
        PodClass::Pending => Some(PodTrouble::Pending),
        PodClass::Running | PodClass::Succeeded | PodClass::Other => None,
    }
}

/// When the failure or the wait of a Pod began.
fn since_of(state: &State, pod: &Pod, trouble: PodTrouble, now: UnixMillis) -> Option<UnixMillis> {
    let problem = pod_problem(state, pod, now);
    if trouble.is_failing() {
        return problem
            .and_then(|problem| problem.since)
            .or_else(|| not_ready_since(pod));
    }
    problem
        .filter(|problem| problem.reason == IssueReason::Unschedulable)
        .and_then(|problem| problem.since)
        .or(Some(pod.meta.created_at).filter(|at| *at > 0))
}

fn asks_of(pod: &Pod) -> Asks {
    if pod.phase == Some(PodPhase::Failed) {
        return Asks::Ended;
    }
    pod.requests.map_or(Asks::Nothing, Asks::Some)
}

/// One more, or one less.
fn step(count: &mut u32, add: bool) {
    *count = if add {
        count.saturating_add(1)
    } else {
        count.saturating_sub(1)
    };
}

/// A count as the API writes it.
fn small(count: u32) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

/// What the Pods do to the counts.
impl FleetTracker {
    /// A Pod was read, from the cache or from its watch, beside what `state` holds.
    pub(crate) fn observe(
        &mut self,
        state: &State,
        key: &ObjectKey,
        pod: &Pod,
        row: &PodRow,
        now: UnixMillis,
    ) {
        let hash = key_hash(key);
        let class = pod_class(&row.status, row.severity, pod.phase.as_ref());
        if class == PodClass::Succeeded {
            self.forget(hash);
            return;
        }
        let trouble = trouble_of(class);
        let spot = Spot {
            namespace: self.namespace_index(key.namespace.as_deref().unwrap_or_default()),
            trouble,
            since: trouble.and_then(|trouble| since_of(state, pod, trouble, now)),
            node: pod
                .node_name
                .as_ref()
                .filter(|name| !name.is_empty())
                .map(|name| self.node_id(name.as_str())),
            asks: asks_of(pod),
        };
        let before = self.pods.insert(hash, spot);
        if before == Some(spot) {
            return;
        }
        if let Some(before) = &before {
            self.tally(hash, before, false);
        }
        self.tally(hash, &spot, true);
        if let Some(before) = &before {
            self.release(before);
        }
        if let Some(id) = spot.node
            && before.is_none_or(|before| before.node != spot.node)
        {
            self.refresh(id);
        }
    }

    /// A Pod is gone.
    pub(crate) fn remove(&mut self, key: &ObjectKey) {
        self.forget(key_hash(key));
    }

    /// Forgets the Pods that are not in `keys` (the state of another partition).
    pub(crate) fn keep_only<'a>(&mut self, keys: impl Iterator<Item = &'a ObjectKey>) {
        if self.pods.is_empty() {
            return;
        }
        let kept: HashSet<u64> = keys.map(key_hash).collect();
        let gone: Vec<u64> = self
            .pods
            .keys()
            .filter(|hash| !kept.contains(hash))
            .copied()
            .collect();
        for hash in gone {
            self.forget(hash);
        }
    }

    fn forget(&mut self, hash: u64) {
        if let Some(before) = self.pods.remove(&hash) {
            self.tally(hash, &before, false);
            self.release(&before);
        }
    }

    /// Adds a Pod to every count, or takes it out.
    fn tally(&mut self, hash: u64, spot: &Spot, add: bool) {
        self.dirty = true;
        if let Some(namespace) = self.namespaces.get_mut(usize::from(spot.namespace)) {
            step(&mut namespace.total, add);
            match spot.trouble {
                None => {}
                Some(PodTrouble::Pending) => step(&mut namespace.pending, add),
                Some(PodTrouble::CrashLoop) => step(&mut namespace.crash, add),
                Some(PodTrouble::ImagePull) => step(&mut namespace.image, add),
                Some(PodTrouble::OtherFailure) => step(&mut namespace.other, add),
            }
        }
        if spot.trouble.is_some() {
            self.unwell_changed = true;
            if add {
                self.unwell.insert(spot.rank(hash));
            } else {
                self.unwell.remove(&spot.rank(hash));
            }
        }
        if let Some(entry) = spot.node.and_then(|id| entry_mut(&mut self.nodes, id)) {
            entry.tally(spot, add);
        }
    }

    /// Frees what `spot` was the last to use, and writes the numbers of its Node again.
    fn release(&mut self, spot: &Spot) {
        let index = usize::from(spot.namespace);
        if let Some(namespace) = self.namespaces.get_mut(index)
            && namespace.total == 0
            && !namespace.name.is_empty()
        {
            self.namespace_ids.remove(&namespace.name);
            *namespace = no_namespace();
            self.free_namespaces.push(spot.namespace);
        }
        let Some(id) = spot.node else {
            return;
        };
        match self.entry(id) {
            Some(entry) if entry.pods == 0 && entry.listed.is_none() => self.drop_node(id),
            _ => self.refresh(id),
        }
    }

    fn namespace_index(&mut self, name: &str) -> u16 {
        if let Some(index) = self.namespace_ids.get(name) {
            return *index;
        }
        let index = match self.free_namespaces.pop() {
            Some(index) => index,
            None => match u16::try_from(self.namespaces.len()) {
                Ok(index) if index != NO_NAMESPACE => {
                    self.namespaces.push(no_namespace());
                    index
                }
                // More namespaces than an index can name: their Pods are in no namespace.
                _ => return NO_NAMESPACE,
            },
        };
        let name: Arc<str> = Arc::from(name);
        self.namespaces[usize::from(index)].name = Arc::clone(&name);
        self.namespace_ids.insert(name, index);
        index
    }
}

/// What the readings and the state of the host do to the Nodes.
impl FleetTracker {
    /// The Nodes reading answered.
    pub(crate) fn nodes(&mut self, outcome: &ProbeOutcome) {
        match &outcome.result {
            ProbeResult::Ready {
                value: ProbeValue::Nodes { rows, .. },
                truncated,
            } => self.read_nodes(rows, *truncated, outcome.at),
            ProbeResult::Forbidden => self.miss_nodes(NodesUnread::Forbidden, outcome.at),
            // A failure keeps an earlier reading, as the readings do.
            ProbeResult::Failed(code) if !self.nodes_are_read() => {
                self.miss_nodes(NodesUnread::Failed(*code), outcome.at);
            }
            _ => {}
        }
    }

    fn nodes_are_read(&self) -> bool {
        matches!(self.source, NodeSource::Read { .. })
    }

    fn read_nodes(&mut self, rows: &[NodeRow], truncated: bool, at: UnixMillis) {
        let first = !self.nodes_are_read();
        if first && !rows.is_empty() && rows.iter().all(|row| row.facts.is_none()) {
            // Names without a zone give no seat: the next full turn does.
            return;
        }
        self.turn = self.turn.wrapping_add(1);
        let mut moved = Vec::new();
        for row in rows {
            let id = self.node_id(&row.name);
            let Some(entry) = entry_mut(&mut self.nodes, id) else {
                continue;
            };
            let before = entry.listed.take();
            let not_ready_since = match &before {
                _ if row.ready => None,
                Some(before) if !before.ready => before.not_ready_since,
                Some(_) => Some(at),
                None => (!first).then_some(at),
            };
            let old_zone = entry.seat.and_then(|_| {
                let facts = before.as_ref()?.facts.as_ref()?;
                Some(Arc::clone(&facts.zone))
            });
            let facts = match &row.facts {
                Some(facts) => Some(Facts {
                    zone: facts.zone.as_deref().unwrap_or_default().into(),
                    created_at: facts.created_at,
                    allocatable: facts.allocatable,
                }),
                None => before.and_then(|before| before.facts),
            };
            if old_zone.is_some_and(|old| facts.as_ref().is_some_and(|facts| facts.zone != old)) {
                moved.push(id);
            }
            entry.absent = false;
            entry.listed = Some(Listed {
                turn: self.turn,
                ready: row.ready,
                cordoned: row.cordoned,
                not_ready_since,
                facts,
            });
        }
        let turn = self.turn;
        let mut gone = Vec::new();
        for (id, entry) in entries_mut(&mut self.nodes) {
            if entry
                .listed
                .as_ref()
                .is_some_and(|listed| listed.turn == turn)
            {
                continue;
            }
            entry.absent = true;
            if entry.listed.take().is_some() {
                gone.push(id);
            }
        }
        // The seats given from the Pods are given again anyway.
        if !first {
            moved.extend(&gone);
            self.unseat(&moved);
        }
        for id in gone {
            if self.entry(id).is_some_and(|entry| entry.pods == 0) {
                self.drop_node(id);
            }
        }
        self.source = NodeSource::Read { at, truncated };
        self.answered(at, first);
    }

    fn miss_nodes(&mut self, why: NodesUnread, at: UnixMillis) {
        let was_read = self.nodes_are_read();
        if was_read {
            let mut empty = Vec::new();
            for (id, entry) in entries_mut(&mut self.nodes) {
                entry.listed = None;
                entry.absent = false;
                if entry.pods == 0 {
                    empty.push(id);
                }
            }
            for id in empty {
                self.drop_node(id);
            }
        }
        self.source = NodeSource::SeenByPods { why };
        self.answered(at, was_read);
    }

    /// The Nodes answered; `other_source`: they no longer come from where they came.
    fn answered(&mut self, at: UnixMillis, other_source: bool) {
        self.answered_at.get_or_insert(at);
        self.dirty = true;
        self.nodes_changed = true;
        if self.epoch == 0 {
            return;
        }
        if other_source {
            self.start_over = true;
        } else {
            self.refresh_all();
        }
    }

    /// Which Pods the engine sees.
    pub(crate) fn coverage(&mut self, coverage: PodCoverage, list: PodList) {
        if (self.coverage, self.pod_list) == (coverage, list) {
            return;
        }
        self.coverage = coverage;
        self.pod_list = list;
        self.dirty = true;
        if self.placed_blind && list != PodList::Missing {
            self.placed_blind = false;
            // The Nodes of the Pods were not known when the seats were given.
            self.start_over |= !self.nodes_are_read();
        }
        self.refresh_all();
    }

    /// The host is offline, or no longer.
    pub(crate) fn note_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    /// Whether every Pod of the cluster is known: only then the sum of the requests is that
    /// of the Node.
    fn knows_every_pod(&self) -> bool {
        self.nodes_are_read()
            && self.coverage == PodCoverage::All
            && self.pod_list == PodList::Complete
    }

    /// How much [`FleetTracker::rooms`] can say.
    pub(crate) fn rooms_known(&self) -> RoomsKnown {
        if self.knows_every_pod() {
            RoomsKnown::Whole
        } else if self.nodes_are_read() {
            RoomsKnown::Offers
        } else {
            RoomsKnown::Nothing
        }
    }

    /// The CPU and memory of every Node read: what it offers, and what its Pods ask for
    /// when they are all known. What it uses is not known here.
    pub(crate) fn rooms(&self) -> impl Iterator<Item = (&Arc<str>, Meters)> {
        let sums_hold = self.knows_every_pod();
        let asked = move |sum: u64| sums_hold.then(|| u32::try_from(sum).unwrap_or(u32::MAX));
        entries(&self.nodes).filter_map(move |(_, entry)| {
            let offers = entry.facts()?.allocatable;
            let meter = |sum: u64, limit: Option<u32>| Meter {
                used: None,
                request: asked(sum),
                limit,
            };
            Some((
                &entry.name,
                Meters {
                    cpu: meter(entry.cpu_milli, offers.cpu_milli),
                    memory: meter(entry.memory_mib, offers.memory_mib),
                },
            ))
        })
    }

    /// Whether a Node stands on a seat, or should.
    fn wants_seat(&self, entry: &NodeEntry) -> bool {
        match self.source {
            NodeSource::Waiting => false,
            NodeSource::Read { .. } => entry.facts().is_some(),
            NodeSource::SeenByPods { .. } => entry.pods > 0,
        }
    }

    /// Nodes that exist and do not stand anywhere yet.
    fn unplaced(&self) -> u32 {
        let new_ones = match self.source {
            NodeSource::Waiting => false,
            // A list that was cut names the others never.
            NodeSource::Read { truncated, .. } => !truncated,
            NodeSource::SeenByPods { .. } => true,
        };
        let count = entries(&self.nodes)
            .filter(|(_, entry)| {
                entry.seat.is_none() && (entry.listed.is_some() || (new_ones && !entry.absent))
            })
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }
}

/// The Nodes and their seats.
impl FleetTracker {
    fn entry(&self, id: NodeId) -> Option<&NodeEntry> {
        self.nodes.get(id as usize)?.as_ref()
    }

    /// The entry of a Node, made at its first mention.
    fn node_id(&mut self, name: &str) -> NodeId {
        if let Some(id) = self.node_ids.get(name) {
            return *id;
        }
        let name: Arc<str> = Arc::from(name);
        let entry = Some(NodeEntry::new(Arc::clone(&name)));
        let id = match self.free_nodes.pop() {
            Some(id) => {
                self.nodes[id as usize] = entry;
                id
            }
            None => {
                self.nodes.push(entry);
                // Never more Nodes than Pods and rows: far under u32.
                (self.nodes.len() - 1) as NodeId
            }
        };
        self.node_ids.insert(name, id);
        self.nodes_changed = true;
        id
    }

    fn drop_node(&mut self, id: NodeId) {
        self.unseat(&[id]);
        if let Some(entry) = self.nodes.get_mut(id as usize).and_then(Option::take) {
            self.node_ids.remove(&entry.name);
            self.free_nodes.push(id);
            self.nodes_changed = true;
        }
    }

    /// Leaves a blank panel where these Nodes stood. Their Pods stay in every count but
    /// those of a seat.
    fn unseat(&mut self, ids: &[NodeId]) {
        for id in ids {
            let Some(entry) = entry_mut(&mut self.nodes, *id) else {
                continue;
            };
            let Some(seat) = entry.seat.take() else {
                continue;
            };
            let at = usize::from(seat);
            self.left[at] = Some(Arc::clone(&entry.name));
            self.occupants[at] = None;
            self.seats[at] = None;
            self.dirty = true;
            self.unwell_changed = true;
        }
    }

    /// A Node as the UI reads it. `kept` is the list of namespaces it had in the last
    /// snapshot: the same one is shared again.
    fn shown(&self, entry: &NodeEntry, zone: u16, kept: Option<&Arc<[u16]>>) -> FleetNode {
        let listed = entry.listed.as_ref();
        let namespaces = entry.namespaces.iter().map(|(index, _)| *index);
        FleetNode {
            name: Arc::clone(&entry.name),
            zone,
            ready: listed.map(|listed| listed.ready),
            cordoned: listed.is_some_and(|listed| listed.cordoned),
            not_ready_since: listed.and_then(|listed| listed.not_ready_since),
            allocatable: entry
                .facts()
                .map(|facts| facts.allocatable)
                .unwrap_or_default(),
            requested: self.knows_every_pod().then(|| NodeRequests {
                cpu_milli: u32::try_from(entry.cpu_milli).unwrap_or(u32::MAX),
                memory_mib: u32::try_from(entry.memory_mib).unwrap_or(u32::MAX),
                without_request: small(entry.without_request),
                pods: small(entry.pods.saturating_sub(entry.ended)),
            }),
            pods: small(entry.pods),
            failing: small(entry.failing),
            namespaces: match kept {
                Some(kept) if kept.iter().copied().eq(namespaces.clone()) => Arc::clone(kept),
                _ => namespaces.collect(),
            },
        }
    }

    /// Writes the numbers of a Node on its seat, when one of them changed.
    fn refresh(&mut self, id: NodeId) {
        let Some(entry) = self.entry(id) else {
            return;
        };
        let Some(at) = entry.seat.map(usize::from) else {
            return;
        };
        let Some(Some(current)) = self.seats.get(at) else {
            return;
        };
        let fresh = self.shown(entry, current.zone, Some(&current.namespaces));
        if **current != fresh {
            self.seats[at] = Some(Arc::new(fresh));
            self.dirty = true;
        }
    }

    fn refresh_all(&mut self) {
        for id in self.occupants.clone().into_iter().flatten() {
            self.refresh(id);
        }
    }
}

/// The size of the cabinets and the epochs.
impl FleetTracker {
    /// Gives the seats when it is time, then seats the Nodes that came since.
    fn arrange(&mut self, now: UnixMillis) {
        if self.offline && self.source == NodeSource::Waiting && self.pod_list != PodList::Missing {
            self.source = NodeSource::SeenByPods {
                why: NodesUnread::Offline,
            };
        }
        if self.epoch == 0 {
            let waited = self
                .answered_at
                .is_some_and(|at| is_due(Some(at), now, PODS_WAIT_MS));
            let nodes_known = self.source != NodeSource::Waiting;
            if nodes_known && (self.pod_list != PodList::Missing || waited) {
                self.start(now);
            }
            return;
        }
        if self.start_over {
            self.start(now);
            return;
        }
        if self.nodes_changed {
            self.seat_in_blanks();
        }
        let crossed = (self.roster > FLEET_MAX_NODES) != (self.plan == FleetPlan::Flat);
        let rested = is_due(Some(self.placed_at), now, GROWTH_INTERVAL_MS);
        if (self.crowded || crossed) && rested {
            // Nobody stands yet: the size of the cabinets is still open.
            if crossed || self.occupants.iter().all(Option::is_none) {
                self.start(now);
            } else {
                self.grow(now);
            }
        }
    }

    /// The Nodes that should stand and do not, in the order of the seats.
    fn standing_out(&self) -> Vec<NodeId> {
        let mut nodes: Vec<_> = entries(&self.nodes)
            .filter(|(_, entry)| entry.seat.is_none() && self.wants_seat(entry))
            .map(|(id, entry)| (entry.order(), id))
            .collect();
        nodes.sort_unstable();
        nodes.into_iter().map(|(_, id)| id).collect()
    }

    /// Gives every seat: a new epoch.
    fn start(&mut self, now: UnixMillis) {
        for (_, entry) in entries_mut(&mut self.nodes) {
            entry.seat = None;
        }
        let nodes = self.standing_out();
        let plan = plan_of(nodes.len());
        let mut by_zone: BTreeMap<Arc<str>, Vec<NodeId>> = BTreeMap::new();
        for id in &nodes {
            by_zone.entry(self.zone_of(*id)).or_default().push(*id);
        }
        let size = usize::from(cabinet_size(plan));
        let layout: Layout = by_zone
            .into_iter()
            .map(|(zone, nodes)| {
                let mut rest = nodes.into_iter();
                let cabinets = fill_of(plan, rest.len())
                    .into_iter()
                    .map(|count| {
                        let mut cabinet: Vec<Option<NodeId>> =
                            rest.by_ref().take(usize::from(count)).map(Some).collect();
                        cabinet.resize(size, None);
                        cabinet
                    })
                    .collect();
                (zone, cabinets)
            })
            .collect();
        self.placed_blind = self.pod_list == PodList::Missing;
        self.stand(plan, layout, now);
        self.roster = nodes.len();
    }

    /// Adds the missing cabinets at the end of their zones: a new epoch. Every cabinet
    /// keeps its Nodes.
    fn grow(&mut self, now: UnixMillis) {
        let size = usize::from(cabinet_size(self.plan));
        let mut layout = Layout::new();
        for (cabinet, nodes) in self.cabinets.iter().zip(self.occupants.chunks(size)) {
            let zone = Arc::clone(&self.zones[usize::from(cabinet.zone)]);
            layout.entry(zone).or_default().push(nodes.to_vec());
        }
        // A zone nobody stands in any more goes away with its panels.
        layout.retain(|_, cabinets| cabinets.iter().flatten().any(Option::is_some));
        for id in self.standing_out() {
            let cabinets = layout.entry(self.zone_of(id)).or_default();
            match cabinets.iter_mut().flatten().find(|seat| seat.is_none()) {
                Some(blank) => *blank = Some(id),
                None => {
                    let mut cabinet = vec![None; size];
                    cabinet[0] = Some(id);
                    cabinets.push(cabinet);
                }
            }
        }
        self.stand(self.plan, layout, now);
    }

    /// Puts the cabinets of `layout` in place, under a new epoch.
    fn stand(&mut self, plan: FleetPlan, layout: Layout, now: UnixMillis) {
        let per_zone: Vec<u16> = layout
            .values()
            .map(|cabinets| u16::try_from(cabinets.len()).unwrap_or(u16::MAX))
            .collect();
        self.plan = plan;
        self.cabinets = cabinets_of(plan, &per_zone);
        self.zones = layout.keys().cloned().collect();
        self.occupants = layout.into_values().flatten().flatten().collect();
        self.epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
        self.placed_at = now;
        self.left = vec![None; self.occupants.len()];
        self.start_over = false;
        self.crowded = false;
        self.nodes_changed = false;
        self.unwell_changed = true;
        self.dirty = true;
        let size = usize::from(cabinet_size(plan));
        let mut seats = Vec::with_capacity(self.occupants.len());
        for (index, occupant) in self.occupants.iter().enumerate() {
            let (Some(id), Ok(seat)) = (*occupant, Seat::try_from(index)) else {
                seats.push(None);
                continue;
            };
            if let Some(entry) = entry_mut(&mut self.nodes, id) {
                entry.seat = Some(seat);
            }
            let zone = self
                .cabinets
                .get(index / size)
                .map_or(0, |cabinet| cabinet.zone);
            let node = self.entry(id).map(|entry| self.shown(entry, zone, None));
            seats.push(node.map(Arc::new));
        }
        self.seats = seats;
    }

    /// Seats the new Nodes on the blanks of their zones, one that comes back on its own: a
    /// Node seen by its only Pod goes and comes each time that Pod restarts.
    fn seat_in_blanks(&mut self) {
        self.nodes_changed = false;
        self.crowded = false;
        let waiting = self.standing_out();
        self.roster = self.occupants.iter().flatten().count() + waiting.len();
        for id in waiting {
            let zone = self.zone_of(id);
            let mut blanks = self
                .cabinets
                .iter()
                .filter(|cabinet| self.zones[usize::from(cabinet.zone)] == zone)
                .flat_map(|cabinet| {
                    (cabinet.first..cabinet.first.saturating_add(cabinet.size))
                        .map(|seat| (seat, cabinet.zone))
                })
                .filter(|(seat, _)| {
                    self.occupants
                        .get(usize::from(*seat))
                        .is_some_and(Option::is_none)
                });
            let name = self.entry(id).map(|entry| &entry.name);
            let first = blanks.next();
            let own = first
                .into_iter()
                .chain(blanks)
                .find(|(seat, _)| self.left[usize::from(*seat)].as_ref() == name);
            let Some((seat, zone)) = own.or(first) else {
                self.crowded = true;
                continue;
            };
            let Some(entry) = entry_mut(&mut self.nodes, id) else {
                continue;
            };
            entry.seat = Some(seat);
            let node = self.entry(id).map(|entry| self.shown(entry, zone, None));
            self.occupants[usize::from(seat)] = Some(id);
            self.seats[usize::from(seat)] = node.map(Arc::new);
            self.dirty = true;
            // Its Pods that fail or wait have a seat now.
            self.unwell_changed = true;
        }
    }

    fn zone_of(&self, id: NodeId) -> Arc<str> {
        self.entry(id)
            .and_then(NodeEntry::facts)
            .map(|facts| Arc::clone(&facts.zone))
            .unwrap_or_default()
    }
}

/// The snapshot.
impl FleetTracker {
    /// Moves the seats on at `now`, whether they are on screen or not: a seat never depends
    /// on that. Gives a snapshot when it is `wanted`, something changed and one is due.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        wanted: bool,
        counts: PodCounts,
    ) -> Option<FleetSnapshot> {
        self.arrange(now);
        let back = wanted && !self.was_wanted;
        self.was_wanted = wanted;
        let news = self.dirty || self.counts != counts;
        if !wanted || self.epoch == 0 || !news {
            return None;
        }
        if !back && !is_due(self.published_at, now, FLEET_INTERVAL_MS) {
            return None;
        }
        self.published_at = Some(now);
        self.counts = counts;
        self.dirty = false;
        self.revision = self.revision.wrapping_add(1);
        Some(self.snapshot())
    }

    /// The revision of the last snapshot given.
    pub(crate) fn revision(&self) -> u32 {
        self.revision
    }

    fn snapshot(&mut self) -> FleetSnapshot {
        if std::mem::take(&mut self.unwell_changed) {
            self.shared_unwell = self
                .unwell
                .iter()
                .filter_map(|(_, hash)| {
                    let spot = self.pods.get(hash)?;
                    Some(Unwell {
                        since: spot.since,
                        trouble: spot.trouble?,
                        namespace: spot.namespace,
                        seat: spot.node.and_then(|id| self.entry(id)?.seat),
                    })
                })
                .collect();
        }
        FleetSnapshot {
            epoch: self.epoch,
            revision: self.revision,
            plan: self.plan,
            source: self.source.clone(),
            coverage: self.coverage,
            counts: self.counts,
            zones: self.zone_numbers(),
            zoned: self.zones.iter().any(|zone| !zone.is_empty()),
            cabinets: self.cabinets.clone(),
            seats: self.seats.clone(),
            unplaced: self.unplaced(),
            namespaces: self.namespaces.clone(),
            unwell: Arc::clone(&self.shared_unwell),
        }
    }

    fn zone_numbers(&self) -> Vec<FleetZone> {
        let mut zones: Vec<FleetZone> = self
            .zones
            .iter()
            .map(|name| FleetZone {
                name: Arc::clone(name),
                nodes: 0,
                failing: 0,
            })
            .collect();
        let size = usize::from(cabinet_size(self.plan));
        for (cabinet, nodes) in self.cabinets.iter().zip(self.occupants.chunks(size)) {
            let Some(zone) = zones.get_mut(usize::from(cabinet.zone)) else {
                continue;
            };
            for entry in nodes.iter().flatten().filter_map(|id| self.entry(*id)) {
                zone.nodes += 1;
                zone.failing = zone.failing.saturating_add(entry.failing);
            }
        }
        zones
    }
}

fn no_namespace() -> FleetNamespace {
    FleetNamespace {
        name: Arc::default(),
        crash: 0,
        image: 0,
        other: 0,
        pending: 0,
        total: 0,
    }
}

fn entry_mut(nodes: &mut [Option<NodeEntry>], id: NodeId) -> Option<&mut NodeEntry> {
    nodes.get_mut(id as usize)?.as_mut()
}

fn entries(nodes: &[Option<NodeEntry>]) -> impl Iterator<Item = (NodeId, &NodeEntry)> {
    (0..)
        .zip(nodes)
        .filter_map(|(id, entry)| Some((id, entry.as_ref()?)))
}

fn entries_mut(nodes: &mut [Option<NodeEntry>]) -> impl Iterator<Item = (NodeId, &mut NodeEntry)> {
    (0..)
        .zip(nodes)
        .filter_map(|(id, entry)| Some((id, entry.as_mut()?)))
}

#[cfg(test)]
mod tests {
    use kd_api::{Code, Kind};

    use super::*;
    use crate::model::Interner;
    use crate::overview::{NodeFacts, PodTracker, Probe};
    use crate::table::pod_row;

    const T0: UnixMillis = 1_760_000_000_000;
    const MINUTE: UnixMillis = 60_000;
    const DAY: UnixMillis = 24 * 60 * MINUTE;
    /// 2025-10-01, when the Pods were made.
    const OCTOBER: UnixMillis = 1_759_276_800_000;

    /// The tracker beside the counters, as in the engine, and a clock.
    struct Rig {
        fleet: FleetTracker,
        counters: PodTracker,
        interner: Interner,
        now: UnixMillis,
    }

    /// The key of `namespace/name`, or of a Pod of `payments`.
    fn key(name: &str) -> ObjectKey {
        let (namespace, name) = name.split_once('/').unwrap_or(("payments", name));
        ObjectKey::namespaced(Kind::Pod, namespace, name)
    }

    impl Rig {
        /// Every Pod of the cluster is known.
        fn new() -> Rig {
            let mut fleet = FleetTracker::default();
            fleet.coverage(PodCoverage::All, PodList::Complete);
            Rig {
                fleet,
                counters: PodTracker::new(),
                interner: Interner::new(),
                now: T0,
            }
        }

        /// A Pod that runs, with `more` in place of its own fields.
        fn pod_with(&mut self, name: &str, node: Option<&str>, more: serde_json::Value) {
            let key = key(name);
            let mut pod = serde_json::json!({
                "metadata": {
                    "name": key.name,
                    "namespace": key.namespace,
                    "uid": "00000000-0000-0000-0000-000000000001",
                    "creationTimestamp": "2025-10-01T00:00:00Z",
                },
                "spec": {"nodeName": node, "containers": [{"name": "app"}]},
                "status": {"phase": "Running"},
            });
            for (part, fields) in more.as_object().expect("an object") {
                for (field, value) in fields.as_object().expect("an object") {
                    pod[part][field] = value.clone();
                }
            }
            let pod =
                crate::decode_pod::decode_pod(&pod.to_string(), &mut self.interner).expect("a Pod");
            let row = pod_row(&key, &pod);
            self.counters.observe(&key, &pod, &row);
            self.fleet
                .observe(&State::new(), &key, &pod, &row, self.now);
        }

        fn pod(&mut self, name: &str, node: &str) {
            self.pod_with(name, Some(node), serde_json::json!({}));
        }

        /// A Pod whose container waits for `reason`, not ready since a day of October.
        fn failing(&mut self, name: &str, node: &str, reason: &str, day: u8) {
            self.pod_with(name, Some(node), asking(250, waits(reason, day)));
        }

        fn crash(&mut self, name: &str, node: &str) {
            self.pod_with(name, Some(node), waits("CrashLoopBackOff", 8));
        }

        fn remove(&mut self, name: &str) {
            self.counters.remove(&key(name));
            self.fleet.remove(&key(name));
        }

        fn read(&mut self, rows: Vec<NodeRow>) {
            self.answer(ProbeResult::Ready {
                value: ProbeValue::Nodes {
                    counts: Default::default(),
                    rows,
                },
                truncated: false,
            });
        }

        fn answer(&mut self, result: ProbeResult) {
            self.fleet.nodes(&ProbeOutcome {
                probe: Probe::Nodes,
                at: self.now,
                result,
            });
        }

        /// The snapshot after `later` ms. Its figures always agree.
        fn after(&mut self, later: DurationMillis) -> Option<FleetSnapshot> {
            self.now += later;
            let snapshot = self.fleet.tick(self.now, true, self.counters.counts())?;
            agrees(&snapshot);
            Some(snapshot)
        }

        /// The snapshot at the next interval.
        fn next(&mut self) -> FleetSnapshot {
            self.after(FLEET_INTERVAL_MS).expect("a snapshot")
        }
    }

    /// The fields of a Pod whose container waits for `reason`.
    fn waits(reason: &str, day: u8) -> serde_json::Value {
        serde_json::json!({"status": {
            "conditions": [{"type": "Ready", "status": "False",
                "lastTransitionTime": format!("2025-10-{day:02}T00:00:00Z")}],
            "containerStatuses": [{"name": "app", "ready": false, "restartCount": 4,
                "image": "i", "imageID": "", "state": {"waiting": {"reason": reason}}}],
        }})
    }

    /// `more`, for a Pod that asks for so many thousandths of a core and as many MiB.
    fn asking(milli: u32, mut more: serde_json::Value) -> serde_json::Value {
        more["spec"] = serde_json::json!({"containers": [{"name": "app",
            "resources": {"requests": {"cpu": format!("{milli}m"),
                "memory": format!("{milli}Mi")}}}]});
        more
    }

    /// Two figures of one thing are the same: the counters, the namespaces, the Nodes, the
    /// zones and the list of the Pods that fail or wait.
    fn agrees(fleet: &FleetSnapshot) {
        let troubles = |of: &dyn Fn(&Unwell) -> bool| {
            [
                PodTrouble::CrashLoop,
                PodTrouble::ImagePull,
                PodTrouble::OtherFailure,
                PodTrouble::Pending,
            ]
            .map(|trouble| {
                let pods = fleet.unwell.iter().filter(|pod| pod.trouble == trouble);
                pods.filter(|pod| of(pod)).count() as u32
            })
        };
        let counts = &fleet.counts;
        assert_eq!(
            troubles(&|_| true),
            [
                counts.crash_loop_back_off,
                counts.image_pull_back_off,
                counts.failed,
                counts.pending
            ]
        );
        let total: u32 = fleet.namespaces.iter().map(|of| of.total).sum();
        assert_eq!(total, counts.total() - counts.succeeded);
        for (index, of) in fleet.namespaces.iter().enumerate() {
            let listed = troubles(&|pod| usize::from(pod.namespace) == index);
            assert_eq!(listed, [of.crash, of.image, of.other, of.pending], "{of:?}");
        }
        let mut zones = vec![(0, 0); fleet.zones.len()];
        for (seat, node) in fleet.seats.iter().enumerate() {
            let listed = troubles(&|pod| pod.seat.map(usize::from) == Some(seat));
            let Some(node) = node else {
                assert_eq!(listed, [0; 4], "nobody stands on seat {seat}");
                continue;
            };
            let failing = listed[..3].iter().sum::<u32>();
            assert_eq!(failing, u32::from(node.failing), "{node:?}");
            let zone = &mut zones[usize::from(node.zone)];
            *zone = (zone.0 + 1, zone.1 + failing);
            assert!(node.namespaces.is_sorted());
            for index in node.namespaces.iter() {
                assert!(fleet.namespaces[usize::from(*index)].total > 0, "{node:?}");
            }
        }
        let said = fleet.zones.iter().map(|zone| (zone.nodes, zone.failing));
        assert_eq!(said.collect::<Vec<_>>(), zones);
        assert!(fleet.unwell.is_sorted_by_key(|pod| pod.since));
    }

    /// What a snapshot says, in one line: the Nodes that hold a Pod (Pods, failing ones, what
    /// they ask for, their namespaces), what fails by zone, each namespace (crash, image,
    /// other, pending, all), and the Pods that fail or wait, with their Node and the day of
    /// October it began.
    fn figures(fleet: &FleetSnapshot) -> String {
        let namespace = |index: u16| &*fleet.namespaces[usize::from(index)].name;
        let nodes = fleet.seats.iter().flatten().filter(|node| node.pods > 0);
        let nodes = nodes.map(|node| {
            let asked = node.requested.expect("every Pod is known");
            assert_eq!(asked.cpu_milli, asked.memory_mib);
            let names: Vec<_> = node.namespaces.iter().copied().map(namespace).collect();
            format!(
                "{} {}/{} {}m+{} {}",
                node.name,
                node.pods,
                node.failing,
                asked.cpu_milli,
                asked.without_request,
                names.join(",")
            )
        });
        let zones = fleet
            .zones
            .iter()
            .map(|zone| format!("{}{}", zone.name, zone.failing));
        let namespaces = fleet.namespaces.iter().filter(|of| of.total > 0).map(|of| {
            let parts = [of.crash, of.image, of.other, of.pending].map(|part| part.to_string());
            format!("{} {}/{}", of.name, parts.concat(), of.total)
        });
        let unwell = fleet.unwell.iter().map(|pod| {
            let node = pod.seat.map_or("-", |seat| {
                fleet.node(seat).map_or("nobody", |node| &*node.name)
            });
            let day = (pod.since.expect("a start") - OCTOBER) / DAY + 1;
            format!("{:?}@{node} {day}", pod.trouble)
        });
        [
            nodes.collect::<Vec<_>>().join(", "),
            zones.collect::<Vec<_>>().join(" "),
            namespaces.collect::<Vec<_>>().join(", "),
            unwell.collect::<Vec<_>>().join(", "),
        ]
        .join(" | ")
    }

    fn node(name: &str, zone: &str, created_at: UnixMillis) -> NodeRow {
        NodeRow {
            name: name.to_string(),
            ready: true,
            cordoned: false,
            facts: Some(NodeFacts {
                zone: Some(zone.to_string()).filter(|zone| !zone.is_empty()),
                created_at: Some(created_at),
                allocatable: NodeAllocatable {
                    pods: Some(3),
                    cpu_milli: Some(4_000),
                    memory_mib: Some(8_192),
                },
            }),
        }
    }

    /// The same Node, in an ordinary turn.
    fn named(row: &NodeRow) -> NodeRow {
        NodeRow {
            facts: None,
            ..row.clone()
        }
    }

    fn names(snapshot: &FleetSnapshot) -> Vec<Option<&str>> {
        snapshot
            .seats
            .iter()
            .map(|seat| seat.as_ref().map(|node| &*node.name))
            .collect()
    }

    fn seated<'a>(snapshot: &'a FleetSnapshot, name: &str) -> &'a Arc<FleetNode> {
        snapshot
            .seats
            .iter()
            .flatten()
            .find(|node| &*node.name == name)
            .expect("the Node stands")
    }

    /// Five Nodes in two zones.
    fn five() -> Vec<NodeRow> {
        vec![
            node("b2", "b", 20),
            node("a3", "a", 30),
            node("a1", "a", 10),
            node("b1", "b", 10),
            node("a2", "a", 20),
        ]
    }

    /// [`five`] without one of them.
    fn without(name: &str) -> Vec<NodeRow> {
        let mut rows = five();
        rows.retain(|row| row.name != name);
        rows
    }

    #[test]
    fn nodes_stand_by_zone_then_age() {
        let mut rig = Rig::new();
        assert!(rig.after(0).is_none(), "the Nodes did not answer");
        for name in ["api-1", "api-2", "api-3", "api-4"] {
            rig.pod(name, "a1");
        }
        rig.read(five());
        let fleet = rig.next();
        assert_eq!(
            names(&fleet),
            [
                Some("a1"),
                Some("a2"),
                Some("a3"),
                None,
                Some("b1"),
                Some("b2")
            ]
        );
        assert_eq!(
            (fleet.plan, fleet.cabinets.len()),
            (FleetPlan::Small, 3),
            "two Nodes in a cabinet"
        );
        assert!(fleet.zoned && fleet.epoch > 0);
        let a1 = seated(&fleet, "a1");
        assert_eq!(
            (a1.pods, a1.allocatable.pods),
            (4, Some(3)),
            "the Pods on one Node count more than its capacity"
        );
        let zones: Vec<_> = fleet
            .zones
            .iter()
            .map(|zone| (&*zone.name, zone.nodes, zone.failing))
            .collect();
        assert_eq!(zones, [("a", 3, 0), ("b", 2, 0)]);
    }

    /// Whatever happens to a Pod, what it had added is taken back from every count.
    #[test]
    fn every_count_follows_a_pod_that_changes_moves_and_goes() {
        let mut rig = Rig::new();
        rig.read(five());
        rig.pod_with("web", Some("a1"), asking(100, serde_json::json!({})));
        rig.pod_with("api", Some("a1"), asking(250, serde_json::json!({})));
        let says = |rig: &mut Rig, what: &str, wanted: &str| {
            assert_eq!(figures(&rig.next()), wanted, "{what}");
        };
        says(
            &mut rig,
            "both run",
            "a1 2/0 350m+0 payments | a0 b0 | payments 0000/2 | ",
        );
        rig.failing("api", "a1", "CrashLoopBackOff", 8);
        says(
            &mut rig,
            "it fails",
            "a1 2/1 350m+0 payments | a1 b0 | payments 1000/2 | CrashLoop@a1 8",
        );
        rig.failing("api", "a1", "ImagePullBackOff", 8);
        says(
            &mut rig,
            "for another reason",
            "a1 2/1 350m+0 payments | a1 b0 | payments 0100/2 | ImagePull@a1 8",
        );
        rig.failing("api", "a1", "ImagePullBackOff", 9);
        says(
            &mut rig,
            "it was well in between",
            "a1 2/1 350m+0 payments | a1 b0 | payments 0100/2 | ImagePull@a1 9",
        );
        // The next Pod of a StatefulSet has its name: the watch may give one change only.
        rig.failing("api", "b1", "CrashLoopBackOff", 9);
        says(
            &mut rig,
            "it moves",
            "a1 1/0 100m+0 payments, b1 1/1 250m+0 payments | a0 b1 | payments 1000/2 \
             | CrashLoop@b1 9",
        );
        let evicted = serde_json::json!({"status": {"phase": "Failed", "reason": "Evicted"}});
        rig.pod_with("api", Some("b1"), asking(250, evicted));
        says(
            &mut rig,
            "it ended: it fails, and asks for nothing any more",
            "a1 1/0 100m+0 payments, b1 1/1 0m+0 payments | a0 b1 | payments 0010/2 \
             | OtherFailure@b1 1",
        );
        rig.pod_with("api", Some("b1"), asking(500, serde_json::json!({})));
        says(
            &mut rig,
            "it runs again, and asks for more",
            "a1 1/0 100m+0 payments, b1 1/0 500m+0 payments | a0 b0 | payments 0000/2 | ",
        );
        let pending = || serde_json::json!({"status": {"phase": "Pending"}});
        rig.pod_with("billing/job", None, pending());
        says(
            &mut rig,
            "another one waits for a Node",
            "a1 1/0 100m+0 payments, b1 1/0 500m+0 payments | a0 b0 \
             | payments 0000/2, billing 0001/1 | Pending@- 1",
        );
        rig.pod_with("billing/job", Some("a1"), pending());
        says(
            &mut rig,
            "it has one, and does not run yet",
            "a1 2/0 100m+1 payments,billing, b1 1/0 500m+0 payments | a0 b0 \
             | payments 0000/2, billing 0001/1 | Pending@a1 1",
        );
        rig.failing("billing/job", "a1", "CreateContainerConfigError", 9);
        says(
            &mut rig,
            "it fails, and its request is known",
            "a1 2/1 350m+0 payments,billing, b1 1/0 500m+0 payments | a1 b0 \
             | payments 0000/2, billing 0010/1 | OtherFailure@a1 9",
        );
        let done = serde_json::json!({"status": {"phase": "Succeeded"}});
        rig.pod_with("billing/job", Some("a1"), done);
        says(
            &mut rig,
            "it is done",
            "a1 1/0 100m+0 payments, b1 1/0 500m+0 payments | a0 b0 | payments 0000/2 | ",
        );
        rig.failing("api", "b1", "CrashLoopBackOff", 9);
        rig.next();
        rig.remove("api");
        says(
            &mut rig,
            "deleted while it fails",
            "a1 1/0 100m+0 payments | a0 b0 | payments 0000/1 | ",
        );
        rig.remove("web");
        rig.remove("web");
        says(&mut rig, "nothing is left", " | a0 b0 |  | ");
    }

    /// A Node that is gone takes its seat away and none of its Pods: they are counted until
    /// the cluster deletes them.
    #[test]
    fn every_count_follows_the_pods_of_a_node_that_goes_away() {
        let mut rig = Rig::new();
        rig.read(five());
        rig.failing("api", "b1", "CrashLoopBackOff", 8);
        rig.pod("web", "b1");
        rig.pod("db", "a1");
        let stands = "a1 1/0 0m+1 payments, b1 2/1 250m+1 payments | a0 b1 | payments 1000/3 \
                      | CrashLoop@b1 8";
        assert_eq!(figures(&rig.next()), stands);

        rig.read(without("b1"));
        let gone = rig.next();
        let left = "a1 1/0 0m+1 payments | a0 b0 | payments 1000/3 | CrashLoop@- 8";
        assert_eq!(figures(&gone), left);
        assert_eq!(gone.zones[1].nodes, 1);
        // Its Pods change without it.
        rig.failing("web", "b1", "ImagePullBackOff", 9);
        assert_eq!(
            figures(&rig.next()),
            "a1 1/0 0m+1 payments | a0 b0 | payments 1100/3 | CrashLoop@- 8, ImagePull@- 9"
        );
        // It is back, in another zone, with the Pods it has now.
        let mut rows = without("b1");
        rows.push(node("b1", "a", 10));
        rig.read(rows);
        assert_eq!(
            figures(&rig.next()),
            "a1 1/0 0m+1 payments, b1 2/2 500m+0 payments | a2 b0 | payments 1100/3 \
             | CrashLoop@b1 8, ImagePull@b1 9"
        );
        // A label that changes takes its Pods along.
        rig.read(five());
        assert_eq!(
            figures(&rig.next()),
            "a1 1/0 0m+1 payments, b1 2/2 500m+0 payments | a0 b2 | payments 1100/3 \
             | CrashLoop@b1 8, ImagePull@b1 9"
        );

        // Gone again, then its Pods are deleted, and it comes back empty.
        rig.read(without("b1"));
        rig.next();
        rig.remove("api");
        rig.remove("web");
        let alone = "a1 1/0 0m+1 payments | a0 b0 | payments 0000/1 | ";
        assert_eq!(figures(&rig.next()), alone);
        rig.read(five());
        let back = rig.next();
        assert_eq!(figures(&back), alone);
        assert_eq!(seated(&back, "b1").pods, 0);
    }

    #[test]
    fn a_pod_that_changes_copies_one_node() {
        let mut rig = Rig::new();
        rig.pod("api-1", "a1");
        rig.pod("api-2", "b1");
        rig.read(five());
        let before = rig.next();
        assert!(rig.after(FLEET_INTERVAL_MS).is_none(), "nothing changed");
        rig.pod("api-1", "a1");
        assert!(rig.after(FLEET_INTERVAL_MS).is_none(), "the same Pod again");

        rig.crash("api-1", "a1");
        let after = rig.next();
        assert_eq!(
            (after.epoch, after.revision),
            (before.epoch, before.revision + 1)
        );
        for (seat, (old, new)) in before.seats.iter().zip(&after.seats).enumerate() {
            let same = match (old, new) {
                (Some(old), Some(new)) => Arc::ptr_eq(old, new),
                (None, None) => true,
                _ => false,
            };
            assert_eq!(same, seat != 0, "seat {seat}");
        }
        let (old, new) = (seated(&before, "a1"), seated(&after, "a1"));
        assert_eq!((old.failing, new.failing), (0, 1));
        assert!(
            Arc::ptr_eq(&old.namespaces, &new.namespaces),
            "its namespaces are the same"
        );
        assert_eq!(after.unwell.len(), 1);
        assert_eq!(
            (after.unwell[0].seat, after.unwell[0].since),
            (Some(0), Some(1_759_881_600_000))
        );
        assert_eq!(
            (after.namespaces[0].crash, after.namespaces[0].total),
            (1, 2)
        );

        // The same Nodes read again change nothing but the time of the reading.
        rig.read(five());
        let read_again = rig.next();
        assert!(Arc::ptr_eq(new, seated(&read_again, "a1")));
    }

    #[test]
    fn a_node_keeps_its_seat_and_a_new_one_takes_a_blank() {
        let mut rig = Rig::new();
        rig.read(five());
        let first = rig.next();

        // Named by an ordinary turn, a2 is gone and a4 has no zone yet.
        let mut rows: Vec<NodeRow> = without("a2").iter().map(named).collect();
        rows.push(named(&node("a4", "a", 40)));
        rig.read(rows);
        let second = rig.next();
        assert_eq!(second.epoch, first.epoch);
        assert_eq!(
            names(&second),
            [Some("a1"), None, Some("a3"), None, Some("b1"), Some("b2")]
        );
        assert_eq!(second.unplaced, 1);

        // Its Pods came before its zone.
        rig.crash("api-1", "a4");
        assert_eq!(rig.next().unwell[0].seat, None);
        let mut rows = without("a2");
        rows.push(node("a4", "a", 5));
        rig.read(rows);
        let third = rig.next();
        assert_eq!((third.epoch, third.unplaced), (first.epoch, 0));
        assert_eq!(
            names(&third),
            [
                Some("a1"),
                Some("a4"),
                Some("a3"),
                None,
                Some("b1"),
                Some("b2")
            ],
            "the first blank of its zone, whatever its age"
        );
        let a4 = seated(&third, "a4");
        assert_eq!((a4.pods, a4.failing), (1, 1));
        assert_eq!(third.unwell[0].seat, Some(1));
    }

    #[test]
    fn a_full_zone_gets_a_cabinet_and_a_new_epoch() {
        let mut rig = Rig::new();
        rig.crash("api-1", "b1");
        rig.pod("api-2", "b1");
        rig.read(five());
        let first = rig.next();

        let mut rows = five();
        rows.push(node("b3", "b", 30));
        rows.push(node("c1", "c", 1));
        rows.push(node("none", "", 1));
        rig.read(rows);
        let waiting = rig.next();
        assert_eq!(waiting.epoch, first.epoch, "one new epoch every 5 s");
        assert_eq!(waiting.unplaced, 3);

        let grown = rig.after(GROWTH_INTERVAL_MS).expect("a snapshot");
        assert!(grown.epoch > first.epoch && grown.unplaced == 0);
        assert_eq!(
            names(&grown),
            [
                Some("none"),
                None, // the Nodes without a zone come first
                Some("a1"),
                Some("a2"),
                Some("a3"),
                None, // zone a, as before
                Some("b1"),
                Some("b2"),
                Some("b3"),
                None, // its cabinet, then a new one
                Some("c1"),
                None,
            ]
        );
        assert_eq!(seated(&grown, "c1").zone, 3);
        let b1 = seated(&grown, "b1");
        assert_eq!((b1.zone, b1.pods, b1.failing), (2, 2, 1));
        assert_eq!(
            (first.unwell[0].seat, grown.unwell[0].seat),
            (Some(4), Some(6)),
            "the Pods follow the seat of their Node"
        );
    }

    #[test]
    fn a_node_that_comes_back_takes_its_own_seat() {
        let mut rig = Rig::new();
        let names_of = ["n1", "n2", "n3"];
        for (pod, name) in ["one", "two", "three"].into_iter().zip(names_of) {
            rig.pod(pod, name);
        }
        rig.answer(ProbeResult::Forbidden);
        let first = rig.next();
        assert_eq!(names(&first), [Some("n1"), Some("n2"), Some("n3"), None]);
        // Nobody may list the Nodes: a Node is seen by its Pod only.
        rig.remove("one");
        rig.remove("three");
        assert_eq!(names(&rig.next()), [None, Some("n2"), None, None]);
        rig.pod("three", "n3");
        let back = rig.next();
        assert_eq!(names(&back), [None, Some("n2"), Some("n3"), None]);
        // Another one takes the first blank.
        rig.pod("four", "n4");
        let new = rig.next();
        assert_eq!(names(&new), [Some("n4"), Some("n2"), Some("n3"), None]);
        assert_eq!(new.epoch, first.epoch);
    }

    #[test]
    fn nodes_nobody_may_read_are_those_of_the_pods() {
        let mut rig = Rig::new();
        rig.pod("api-1", "n1");
        rig.crash("api-2", "n2");
        rig.answer(ProbeResult::Forbidden);
        let fleet = rig.next();
        assert_eq!(
            fleet.source,
            NodeSource::SeenByPods {
                why: NodesUnread::Forbidden
            }
        );
        assert_eq!(
            (names(&fleet), fleet.zoned),
            (vec![Some("n1"), Some("n2")], false)
        );
        let n1 = seated(&fleet, "n1");
        assert_eq!((n1.ready, n1.requested), (None, None));
        assert_eq!(n1.allocatable, NodeAllocatable::default());

        // The right came: the seats are given again from the reading.
        rig.read(vec![
            node("n1", "a", 1),
            node("n2", "a", 2),
            node("n3", "a", 3),
        ]);
        let read = rig.next();
        assert!(read.epoch > fleet.epoch && read.zoned);
        assert_eq!(names(&read), [Some("n1"), Some("n2"), Some("n3"), None]);
        // A failure keeps the reading.
        rig.answer(ProbeResult::Failed(Code::WatchUnreachable));
        assert!(rig.after(FLEET_INTERVAL_MS).is_none());
        // A refusal does not: only the Nodes of the Pods are left.
        rig.answer(ProbeResult::Forbidden);
        let refused = rig.next();
        assert_eq!(names(&refused), [Some("n1"), Some("n2")]);
        assert_eq!(seated(&refused, "n2").failing, 1);
    }

    #[test]
    fn the_seats_wait_for_the_pods_and_for_the_network_only_so_long() {
        let mut rig = Rig::new();
        rig.fleet.coverage(PodCoverage::All, PodList::Missing);
        rig.read(five());
        assert!(rig.after(PODS_WAIT_MS - 1).is_none());
        assert!(rig.after(1).is_some(), "a huge list is counted as it comes");

        // Offline: the Pods of the cache.
        let mut rig = Rig::new();
        rig.fleet.coverage(PodCoverage::All, PodList::Partial);
        rig.pod("api-1", "n1");
        assert!(rig.after(MINUTE).is_none());
        rig.fleet.note_offline(true);
        let fleet = rig.next();
        assert_eq!(names(&fleet), [Some("n1"), None]);
        assert_eq!(
            fleet.source,
            NodeSource::SeenByPods {
                why: NodesUnread::Offline
            }
        );
    }

    #[test]
    fn nothing_is_called_free_when_some_pods_are_not_seen() {
        let mut rig = Rig::new();
        rig.pod_with(
            "api-1",
            Some("a1"),
            serde_json::json!({"spec": {"containers": [{"name": "app",
                "resources": {"requests": {"cpu": "250m", "memory": "1Gi"}}}]}}),
        );
        rig.pod("api-2", "a1");
        // What an evicted Pod asked for is free, its place too.
        let evicted = serde_json::json!({"spec": {"containers": [{"name": "app",
            "resources": {"requests": {"cpu": "1", "memory": "1Gi"}}}]},
            "status": {"phase": "Failed", "reason": "Evicted"}});
        rig.pod_with("api-3", Some("a1"), evicted);
        rig.read(five());
        let all = rig.next();
        assert_eq!(
            seated(&all, "a1").requested,
            Some(NodeRequests {
                cpu_milli: 250,
                memory_mib: 1_024,
                without_request: 1,
                pods: 2,
            })
        );
        assert_eq!(seated(&all, "a1").pods, 3);
        rig.fleet
            .coverage(PodCoverage::Namespaces(2), PodList::Partial);
        let some = rig.next();
        assert_eq!(some.coverage, PodCoverage::Namespaces(2));
        assert_eq!(seated(&some, "a1").requested, None);
        assert_eq!(some.epoch, all.epoch);
        // The list is being read again: the Pods it did not give yet are not free places.
        rig.fleet.coverage(PodCoverage::All, PodList::Partial);
        assert_eq!(seated(&rig.next(), "a1").requested, None);
    }

    #[test]
    fn an_index_is_free_once_nobody_uses_it() {
        let mut rig = Rig::new();
        rig.pod("billing/one", "a1");
        rig.pod("api-1", "a1");
        rig.read(five());
        let first = rig.next();
        let slots = |fleet: &FleetSnapshot| -> Vec<(String, u32)> {
            let of = fleet.namespaces.iter();
            of.map(|of| (of.name.to_string(), of.total)).collect()
        };
        let wanted = |name: &str, total| [(name.to_string(), total), ("payments".to_string(), 1)];
        assert_eq!(slots(&first), wanted("billing", 1));
        assert_eq!(*seated(&first, "a1").namespaces, [0, 1]);
        rig.remove("billing/one");
        let emptied = rig.next();
        assert_eq!(slots(&emptied), wanted("", 0));
        assert_eq!(*seated(&emptied, "a1").namespaces, [1]);

        // Another namespace takes the slot. No Pod and no owner is named, a Secret less than
        // any other.
        let owned = serde_json::json!({"metadata": {"ownerReferences": [{"apiVersion": "v1",
            "kind": "Secret", "name": "db-password",
            "uid": "00000000-0000-0000-0000-000000000003", "controller": true}]}});
        rig.pod_with("search/witness-pod", Some("b1"), owned);
        let reused = rig.next();
        assert_eq!(slots(&reused), wanted("search", 1));
        assert_eq!(*seated(&reused, "a1").namespaces, [1]);
        assert_eq!(*seated(&reused, "b1").namespaces, [0]);
        let said = format!("{reused:?}");
        assert!(!said.contains("db-password") && !said.contains("witness-pod"));
    }

    #[test]
    fn a_node_that_turns_not_ready_is_dated_when_it_was_seen() {
        let mut rig = Rig::new();
        let mut rows = five();
        rows[0].ready = false;
        rig.read(rows.clone());
        let first = rig.next();
        assert_eq!(seated(&first, "b2").ready, Some(false));
        assert_eq!(
            seated(&first, "b2").not_ready_since,
            None,
            "since before the app"
        );
        rows[1].ready = false;
        rows[1].cordoned = true;
        rig.read(rows);
        let seen_at = rig.now;
        let second = rig.next();
        let a3 = seated(&second, "a3");
        assert_eq!((a3.not_ready_since, a3.cordoned), (Some(seen_at), true));
    }

    #[test]
    fn waiting_pods_leaving_ones_and_ended_ones() {
        let mut rig = Rig::new();
        rig.pod_with(
            "waits",
            None,
            serde_json::json!({"status": {"phase": "Pending", "conditions": [
                {"type": "PodScheduled", "status": "False", "reason": "Unschedulable",
                    "message": "0/3 nodes", "lastTransitionTime": "2025-10-08T00:00:00Z"}]}}),
        );
        rig.pod_with(
            "leaves",
            Some("a1"),
            serde_json::json!({"metadata": {"deletionTimestamp": "2025-10-09T00:00:00Z"}}),
        );
        rig.pod_with(
            "ended",
            Some("a1"),
            serde_json::json!({"status": {"phase": "Succeeded"}}),
        );
        // It failed before it had a Node.
        rig.pod_with(
            "failed",
            None,
            serde_json::json!({"status": {"phase": "Failed", "reason": "Preempting"}}),
        );
        rig.read(five());
        let fleet = rig.next();
        assert_eq!((fleet.unwell.len(), fleet.namespaces[0].total), (2, 3));
        let unwell: Vec<_> = fleet
            .unwell
            .iter()
            .map(|pod| (pod.trouble, pod.seat, pod.since))
            .collect();
        assert_eq!(
            unwell,
            [
                (PodTrouble::OtherFailure, None, Some(OCTOBER)),
                (PodTrouble::Pending, None, Some(1_759_881_600_000)),
            ]
        );
        let a1 = seated(&fleet, "a1");
        assert_eq!((a1.pods, a1.failing), (1, 0), "the one that leaves is well");
    }

    #[test]
    fn above_five_hundred_nodes_the_plan_is_flat() {
        let mut rig = Rig::new();
        let mut rows: Vec<NodeRow> = (0..500)
            .map(|index| node(&format!("n{index:03}"), "a", index))
            .collect();
        rig.crash("api-1", "n000");
        rig.read(rows.clone());
        let large = rig.next();
        assert_eq!((large.plan, large.seats.len()), (FleetPlan::Large, 504));

        rows.push(node("n500", "a", 500));
        rig.read(rows);
        let flat = rig.after(GROWTH_INTERVAL_MS).expect("a snapshot");
        assert_eq!(flat.plan, FleetPlan::Flat);
        assert_eq!(flat.seats.iter().flatten().count(), 501);
        let n000 = seated(&flat, "n000");
        assert_eq!((n000.pods, n000.failing), (1, 1), "every Node is counted");
    }

    #[test]
    fn the_next_engine_of_a_context_keeps_the_seats() {
        let mut rig = Rig::new();
        rig.crash("api-1", "a1");
        rig.pod("api-2", "a1");
        rig.read(five());
        let before = rig.next();
        // Its counters start again from the Pods of its state.
        let kept = [key("api-2")];
        rig.fleet.keep_only(kept.iter());
        rig.counters = PodTracker::new();
        rig.pod("api-2", "a1");
        let after = rig.next();
        assert_eq!((after.epoch, names(&after)), (before.epoch, names(&before)));
        let a1 = seated(&after, "a1");
        assert_eq!((a1.pods, a1.failing), (1, 0));
        assert!(after.unwell.is_empty());
    }

    #[test]
    fn nothing_is_published_while_nobody_looks() {
        let mut rig = Rig::new();
        rig.read(five());
        let counts = PodCounts::default();
        assert!(rig.fleet.tick(T0, false, counts).is_none());
        assert!(
            rig.fleet.tick(T0 + 1, true, counts).is_some(),
            "the seats were ready"
        );
        rig.pod("api-1", "a1");
        assert!(
            rig.fleet.tick(T0 + 2, true, counts).is_none(),
            "once a second"
        );
        assert!(rig.fleet.tick(T0 + 3, false, counts).is_none());
        assert!(
            rig.fleet.tick(T0 + 4, true, counts).is_some(),
            "at once when it comes back"
        );
    }
}
