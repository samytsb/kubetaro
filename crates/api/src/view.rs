//! The published table view.
//!
//! The core owns order, filter and freeze, and publishes an immutable ordered view at
//! each change. The UI loads the current snapshot from a [`ViewCell`] and slices its own
//! window of rows from it, synchronously: scrolling never crosses the channel.

use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use crate::freshness::Freshness;
use crate::key::{Kind, ObjectKey};

/// The tables of v0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableId {
    /// The Pods table.
    Pods,
    /// The ExternalSecrets table.
    ExternalSecrets,
    /// The generic table of the open kind, see [`crate::resources`].
    Resources,
}

/// The column a table is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    /// Default sort: severity (highest first), then namespace, then name.
    Severity,
    /// Name (both tables).
    Name,
    /// Namespace (both tables).
    Namespace,
    /// Ready count (Pods).
    Ready,
    /// Status (Pods).
    Status,
    /// Restarts (Pods).
    Restarts,
    /// CPU used (Pods, Nodes).
    Cpu,
    /// Memory used (Pods, Nodes).
    Memory,
    /// How full the volume is (PersistentVolumeClaims).
    Filled,
    /// In how long the volume is full (PersistentVolumeClaims).
    FullIn,
    /// Node (Pods).
    Node,
    /// Age, from the creation time (Pods).
    Age,
    /// Store (ExternalSecrets).
    Store,
    /// Sync state (ExternalSecrets).
    State,
    /// Last successful sync (ExternalSecrets).
    LastSuccess,
    /// A column of the server, by its index in [`crate::resources::KindView::columns`]
    /// (generic table): sorted by its type (numbers, times, then text).
    Cell(u16),
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

/// A sort column and its direction. The default is [`SortColumn::Severity`], descending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SortSpec {
    /// Column to sort by.
    pub column: SortColumn,
    /// Direction.
    pub direction: SortDirection,
}

impl Default for SortSpec {
    fn default() -> Self {
        SortSpec {
            column: SortColumn::Severity,
            direction: SortDirection::Descending,
        }
    }
}

/// A built-in saved view of a list (Triage "views": the tabs of the main bar): which
/// rows it keeps. The core filters by it ([`crate::Command::SetView`]), with the
/// namespace and the filter text, and counts the rows of each view
/// ([`TableSnapshot::view_counts`]).
///
/// A row belongs to the views of its [`ViewMarks`], read from what the row already holds
/// (its severity, its status, its cells): a view never costs a request.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ListView {
    /// Every row.
    #[default]
    All,
    /// Failing rows ([`crate::rows::Severity::Failing`]).
    Failing,
    /// Rows that need attention ([`crate::rows::Severity::Warning`]).
    Warning,
    /// Pods that are starting: `Pending`, `ContainerCreating`, `PodInitializing`,
    /// `Init:n/m`.
    Pending,
    /// Pods with a container that restarted at least once (`Restarts` > 0).
    Restarting,
    /// Deployments with fewer available replicas than desired.
    Unavailable,
    /// Deployments whose rollout is under way (fewer up-to-date replicas than desired);
    /// Argo CD Applications whose health is `Progressing`.
    Progressing,
    /// ExternalSecrets whose last sync is late (the `Late` state).
    Late,
    /// Argo CD Applications whose health is `Degraded` or `Missing`.
    Degraded,
    /// Argo CD Applications `OutOfSync`.
    OutOfSync,
    /// cert-manager Certificates whose `Ready` is not `True`.
    NotReady,
    /// cert-manager Certificates expired or with less than 7 days left, when the row
    /// arrived (as their severity: a row is read again when it changes).
    Expiring,
}

impl ListView {
    /// The views a row can belong to (every view but [`ListView::All`]), in the order
    /// of their bits in [`ViewMarks`] and of [`ViewCounts`].
    pub const MARKED: [ListView; 11] = [
        ListView::Failing,
        ListView::Warning,
        ListView::Pending,
        ListView::Restarting,
        ListView::Unavailable,
        ListView::Progressing,
        ListView::Late,
        ListView::Degraded,
        ListView::OutOfSync,
        ListView::NotReady,
        ListView::Expiring,
    ];

    /// The views of the Pods list after "All".
    pub const PODS: [ListView; 3] = [ListView::Failing, ListView::Pending, ListView::Restarting];

    /// The views of the ExternalSecrets list after "All".
    pub const EXTERNAL_SECRETS: [ListView; 2] = [ListView::Failing, ListView::Late];

    /// The place of this view in [`ListView::MARKED`], `None` for [`ListView::All`].
    fn bit(self) -> Option<u32> {
        ListView::MARKED
            .iter()
            .position(|view| *view == self)
            .and_then(|index| u32::try_from(index).ok())
    }
}

/// The saved views a row belongs to, besides [`ListView::All`] (one bit per view of
/// [`ListView::MARKED`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ViewMarks(pub u16);

impl ViewMarks {
    /// No view but "All".
    pub const NONE: ViewMarks = ViewMarks(0);

    /// The marks of these views.
    pub fn of(views: &[ListView]) -> ViewMarks {
        views
            .iter()
            .fold(ViewMarks::NONE, |marks, view| marks.with(*view))
    }

    /// These marks and `view`.
    #[must_use]
    pub fn with(self, view: ListView) -> ViewMarks {
        match view.bit() {
            Some(bit) => ViewMarks(self.0 | (1 << bit)),
            None => self,
        }
    }

    /// These marks, and `view` when `on`.
    #[must_use]
    pub fn with_if(self, view: ListView, on: bool) -> ViewMarks {
        if on { self.with(view) } else { self }
    }

    /// Whether a row of these marks is in `view` ([`ListView::All`] holds every row).
    pub fn contains(self, view: ListView) -> bool {
        match view.bit() {
            Some(bit) => self.0 & (1 << bit) != 0,
            None => true,
        }
    }
}

/// How many rows each saved view holds, among the rows of the namespace and the filter
/// text of the table (the view itself aside).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ViewCounts {
    /// The rows of "All".
    pub all: u32,
    /// The rows of each view of [`ListView::MARKED`], in that order.
    pub marked: [u32; 11],
}

impl ViewCounts {
    /// The rows of `view`.
    pub fn get(&self, view: ListView) -> u32 {
        match view.bit() {
            Some(bit) => self.marked[bit as usize],
            None => self.all,
        }
    }

    /// Counts one more row of these marks.
    pub fn add(&mut self, marks: ViewMarks) {
        self.all = self.all.saturating_add(1);
        for (bit, count) in self.marked.iter_mut().enumerate() {
            if marks.0 & (1 << bit) != 0 {
                *count = count.saturating_add(1);
            }
        }
    }

    /// Counts one row of these marks less.
    pub fn remove(&mut self, marks: ViewMarks) {
        self.all = self.all.saturating_sub(1);
        for (bit, count) in self.marked.iter_mut().enumerate() {
            if marks.0 & (1 << bit) != 0 {
                *count = count.saturating_sub(1);
            }
        }
    }
}

/// The longest namespace name (an RFC 1123 DNS label).
pub const MAX_NAMESPACE_LEN: usize = 63;

/// Whether `name` is a namespace name: an RFC 1123 DNS label (lowercase letters,
/// digits and `-`, 63 bytes at most, no `-` at either end).
pub fn is_namespace_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAMESPACE_LEN
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// The namespaces a list is limited to, sorted, without duplicates. Empty means every
/// namespace ("Tous les namespaces"). It is one choice for every namespaced list
/// ([`crate::Command::SetNamespace`], [`crate::Command::SetKindNamespace`]); an empty
/// name is never kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NamespaceFilter(std::collections::BTreeSet<String>);

impl NamespaceFilter {
    /// Every namespace.
    pub fn all() -> Self {
        NamespaceFilter::default()
    }

    /// One namespace (every namespace when `namespace` is empty).
    pub fn one(namespace: impl Into<String>) -> Self {
        NamespaceFilter::from_names([namespace.into()])
    }

    /// These namespaces (empty names are dropped; none left is every namespace).
    pub fn from_names<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        NamespaceFilter(
            names
                .into_iter()
                .map(Into::into)
                .filter(|name| !name.is_empty())
                .collect(),
        )
    }

    /// Whether every namespace is shown (no namespace picked).
    pub fn is_all(&self) -> bool {
        self.0.is_empty()
    }

    /// How many namespaces are picked (0: every namespace).
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether no namespace is picked (every namespace is shown).
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `namespace` is picked.
    pub fn contains(&self, namespace: &str) -> bool {
        self.0.contains(namespace)
    }

    /// Whether a row of `namespace` (`None`: a cluster-scoped object) is shown: every
    /// row when no namespace is picked, else a row of a namespace picked.
    pub fn allows(&self, namespace: Option<&str>) -> bool {
        self.0.is_empty() || namespace.is_some_and(|namespace| self.0.contains(namespace))
    }

    /// The one namespace picked, when exactly one is.
    pub fn single(&self) -> Option<&str> {
        match self.0.len() {
            1 => self.0.first().map(String::as_str),
            _ => None,
        }
    }

    /// The namespaces picked, sorted.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// Adds `namespace` (an empty name changes nothing); returns whether it was added.
    pub fn insert(&mut self, namespace: &str) -> bool {
        !namespace.is_empty() && self.0.insert(namespace.to_string())
    }

    /// Removes `namespace`; returns whether it was picked.
    pub fn remove(&mut self, namespace: &str) -> bool {
        self.0.remove(namespace)
    }

    /// Adds `namespace` when it is not picked, else removes it (the last one removed
    /// is every namespace again).
    pub fn toggle(&mut self, namespace: &str) {
        if !self.remove(namespace) {
            self.insert(namespace);
        }
    }

    /// Keeps only the namespaces `keep` accepts; returns whether one was dropped.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) -> bool {
        let before = self.0.len();
        self.0.retain(|namespace| keep(namespace));
        self.0.len() != before
    }
}

impl<'a> IntoIterator for &'a NamespaceFilter {
    type Item = &'a String;
    type IntoIter = std::collections::btree_set::Iter<'a, String>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Freshness and undecoded count of one namespace (or of the whole kind) shown in a table
/// section header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionFreshness {
    /// Kind of the source.
    pub kind: Kind,
    /// Namespace of a per-namespace source, `None` for the whole kind.
    pub namespace: Option<String>,
    /// Freshness of the source.
    pub freshness: Freshness,
    /// Number of objects that could not be decoded in this scope.
    pub undecoded: u32,
}

/// The rows checked in one table (for a group action, [`crate::group`]). The core owns
/// them: only it sees the rows a filter hides, the removals and the replacements.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableChecks {
    /// Serial of the last [`crate::Command::CheckRows`] applied (0: none).
    pub serial: u64,
    /// The keys checked, the hidden ones included. A sorted persistent set: a clone is
    /// `O(1)`, and its JSON form is stable.
    pub keys: rpds::RedBlackTreeSetSync<ObjectKey>,
    /// How many of them the filter, the view or the namespaces hide.
    pub hidden: u32,
    /// Every row shown and not deleted is checked, and there is at least one.
    pub all_shown: bool,
}

/// A change of the checks of a table ([`crate::Command::CheckRows`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum CheckChange {
    /// Checks these rows. A key that is not shown, or deleted, is ignored.
    Check {
        /// The rows.
        keys: Vec<ObjectKey>,
    },
    /// Unchecks these rows.
    Uncheck {
        /// The rows.
        keys: Vec<ObjectKey>,
    },
    /// Checks or unchecks every row shown. Hidden checks stay.
    Shown {
        /// `true` checks them, `false` unchecks them.
        checked: bool,
    },
    /// Unchecks everything, the hidden rows too.
    Clear,
}

/// One immutable published view of a table.
///
/// `rows` is a persistent vector: publishing a new view after one delta shares most of
/// its memory with the previous view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableSnapshot<R> {
    /// Context generation this view belongs to.
    pub context_gen: u64,
    /// Generation of this view; strictly increases at each publish of this table.
    pub view_gen: u64,
    /// The table.
    pub table: TableId,
    /// The rows, filtered and in display order.
    pub rows: rpds::VectorSync<R>,
    /// Number of rows before the filter.
    pub unfiltered_count: u32,
    /// How many of `rows` are deleted and kept greyed by a frozen order:
    /// `unfiltered_count` leaves them out.
    #[serde(default)]
    pub greyed: u32,
    /// The current filter text, as the UI sent it ([`crate::search`]).
    pub filter: String,
    /// The namespaces the rows are limited to ([`crate::Command::SetNamespace`]), empty
    /// for every namespace. It applies with the filter text.
    #[serde(default, skip_serializing_if = "NamespaceFilter::is_all")]
    pub namespace: NamespaceFilter,
    /// The namespaces that hold rows, sorted (before the filters): the choices of the
    /// namespace token, with those of the other lists.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub namespaces: Vec<String>,
    /// The saved view the rows are limited to ([`crate::Command::SetView`]); it applies
    /// with the namespace and the filter text.
    #[serde(default)]
    pub view: ListView,
    /// The rows of each saved view among those of the namespace and the filter text.
    #[serde(default)]
    pub view_counts: ViewCounts,
    /// The current sort.
    pub sort: SortSpec,
    /// The selected row, if any.
    pub selected: Option<ObjectKey>,
    /// The rows checked for a group action.
    #[serde(default)]
    pub checks: TableChecks,
    /// The order is frozen (a row is selected or checked, or the table scrolled).
    pub frozen: bool,
    /// Number of updates waiting for a reorder ("n updates · R to reorder").
    pub pending_updates: u32,
    /// `false` above 20 changes per second: the UI does not highlight changed rows.
    pub highlight_changes: bool,
    /// Freshness of each source feeding the table.
    pub sections: Vec<SectionFreshness>,
}

impl<R: Clone> TableSnapshot<R> {
    /// An empty view of `table`, used before the first publish.
    pub fn empty(table: TableId) -> Self {
        TableSnapshot {
            context_gen: 0,
            view_gen: 0,
            table,
            rows: rpds::VectorSync::new_sync(),
            unfiltered_count: 0,
            greyed: 0,
            filter: String::new(),
            namespace: NamespaceFilter::all(),
            namespaces: Vec::new(),
            view: ListView::All,
            view_counts: ViewCounts::default(),
            sort: SortSpec::default(),
            selected: None,
            checks: TableChecks::default(),
            frozen: false,
            pending_updates: 0,
            highlight_changes: true,
            sections: Vec::new(),
        }
    }

    /// The rows of the window that starts at `start` and holds at most `len` rows.
    ///
    /// Rows are read by index, so a window deep in a long view costs `O(len log n)`,
    /// not `O(start)`.
    pub fn window(&self, start: usize, len: usize) -> impl Iterator<Item = &R> {
        let end = start.saturating_add(len).min(self.rows.len());
        (start..end).filter_map(|index| self.rows.get(index))
    }

    /// Number of rows of the view (after the filter).
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Position of the row with this key, if visible.
    pub fn position_of(&self, key: &ObjectKey) -> Option<usize>
    where
        R: HasKey,
    {
        self.rows.iter().position(|row| row.key() == key)
    }

    /// Whether the object with this key was deleted, its row kept greyed by a frozen order.
    pub fn is_greyed(&self, key: &ObjectKey) -> bool
    where
        R: HasKey,
    {
        self.greyed > 0
            && self
                .rows
                .iter()
                .any(|row| row.deleted() && row.key() == key)
    }
}

/// A row that has an object key.
pub trait HasKey {
    /// The key of the object shown by this row.
    fn key(&self) -> &ObjectKey;
    /// Whether the object was deleted while the order is frozen.
    fn deleted(&self) -> bool;
}

impl HasKey for crate::rows::PodRow {
    fn key(&self) -> &ObjectKey {
        &self.key
    }

    fn deleted(&self) -> bool {
        self.deleted
    }
}

impl HasKey for crate::rows::ExternalSecretRow {
    fn key(&self) -> &ObjectKey {
        &self.key
    }

    fn deleted(&self) -> bool {
        self.deleted
    }
}

/// The shared cell that holds the latest published view of one table.
///
/// The core calls [`ViewCell::publish`]; the UI calls [`ViewCell::load`] whenever it
/// renders, and gets an `Arc` it can keep for the frame. Cloning a cell shares it.
/// This type has no serde form: it is a handle, not data.
#[derive(Debug, Clone)]
pub struct ViewCell<R> {
    current: Arc<ArcSwap<TableSnapshot<R>>>,
}

impl<R: Clone> ViewCell<R> {
    /// A cell that holds an empty view of `table`.
    pub fn new(table: TableId) -> Self {
        ViewCell {
            current: Arc::new(ArcSwap::from_pointee(TableSnapshot::empty(table))),
        }
    }

    /// The latest published view.
    pub fn load(&self) -> Arc<TableSnapshot<R>> {
        self.current.load_full()
    }

    /// Replaces the published view (core side).
    pub fn publish(&self, snapshot: TableSnapshot<R>) {
        self.current.store(Arc::new(snapshot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::{PodRow, ReadyCount, Severity};

    fn row(name: &str) -> PodRow {
        PodRow {
            key: ObjectKey::namespaced(Kind::Pod, "default", name),
            ready: ReadyCount { ready: 1, total: 1 },
            status: "Running".to_string(),
            severity: Severity::Healthy,
            restarts: 0,
            last_restart_at: None,
            node: None,
            created_at: 0,
            labels: Default::default(),
            meters: Default::default(),
            deleted: false,
        }
    }

    /// The filter of every list: sorted, no duplicate, no empty name; empty is every
    /// namespace; a cluster-scoped row shows only with every namespace; its JSON form
    /// is a plain list.
    #[test]
    fn a_namespace_filter_is_a_sorted_set_and_empty_is_every_namespace() {
        let all = NamespaceFilter::all();
        assert!(all.is_all() && all.allows(Some("web")) && all.allows(None));
        assert_eq!(NamespaceFilter::one(""), all);
        let mut picked = NamespaceFilter::from_names(["web", "api", "", "web"]);
        assert_eq!(picked.iter().collect::<Vec<_>>(), ["api", "web"]);
        assert_eq!(picked.single(), None);
        assert!(picked.allows(Some("api")) && !picked.allows(Some("db")));
        assert!(!picked.allows(None), "a cluster-scoped row");
        picked.toggle("api");
        assert_eq!(picked.single(), Some("web"));
        picked.toggle("web");
        assert!(picked.is_all(), "the last one removed is every namespace");
        let json =
            serde_json::to_string(&NamespaceFilter::from_names(["b", "a"])).unwrap_or_default();
        assert_eq!(json, r#"["a","b"]"#);
        assert!(is_namespace_name("team-a1"));
        for bad in ["", "-a", "a-", "Web", "a.b", &"a".repeat(64)] {
            assert!(!is_namespace_name(bad), "{bad}");
        }
    }

    #[test]
    fn published_view_is_visible_to_readers() {
        let cell: ViewCell<PodRow> = ViewCell::new(TableId::Pods);
        let reader = cell.clone();
        let mut snapshot = TableSnapshot::empty(TableId::Pods);
        snapshot.view_gen = 1;
        snapshot.rows = snapshot.rows.push_back(row("a")).push_back(row("b"));
        cell.publish(snapshot);
        let seen = reader.load();
        assert_eq!(seen.view_gen, 1);
        let names: Vec<&str> = seen.window(1, 5).map(|row| row.key.name.as_str()).collect();
        assert_eq!(names, vec!["b"]);
        assert_eq!(seen.position_of(&row("b").key), Some(1));
    }

    #[test]
    fn window_stops_at_the_end_of_the_view() {
        let mut snapshot: TableSnapshot<PodRow> = TableSnapshot::empty(TableId::Pods);
        for name in ["a", "b", "c"] {
            snapshot.rows.push_back_mut(row(name));
        }
        assert_eq!(snapshot.row_count(), 3);
        let names: Vec<&str> = snapshot
            .window(2, usize::MAX)
            .map(|row| row.key.name.as_str())
            .collect();
        assert_eq!(names, vec!["c"]);
        assert_eq!(snapshot.window(5, 2).count(), 0);
    }

    #[test]
    fn view_marks_and_counts_follow_the_marked_views() {
        let marks = ViewMarks::of(&[ListView::Failing, ListView::Restarting]);
        assert!(marks.contains(ListView::All));
        assert!(marks.contains(ListView::Failing));
        assert!(marks.contains(ListView::Restarting));
        assert!(!marks.contains(ListView::Pending));
        assert_eq!(
            ViewMarks::NONE.with_if(ListView::Late, false),
            ViewMarks::NONE
        );
        let mut counts = ViewCounts::default();
        counts.add(marks);
        counts.add(ViewMarks::NONE);
        assert_eq!(counts.get(ListView::All), 2);
        assert_eq!(counts.get(ListView::Failing), 1);
        assert_eq!(counts.get(ListView::Pending), 0);
        counts.remove(marks);
        assert_eq!(counts.get(ListView::All), 1);
        assert_eq!(counts.get(ListView::Restarting), 0);
        // Every marked view has its own bit.
        let every = ViewMarks::of(&ListView::MARKED);
        assert_eq!(every.0.count_ones() as usize, ListView::MARKED.len());
    }

    #[test]
    fn snapshot_round_trips_through_json() {
        let mut snapshot: TableSnapshot<PodRow> = TableSnapshot::empty(TableId::Pods);
        snapshot.rows = snapshot.rows.push_back(row("a"));
        snapshot.checks.serial = 3;
        snapshot.checks.keys.insert_mut(row("a").key);
        snapshot.checks.all_shown = true;
        let json = serde_json::to_string(&snapshot).unwrap();
        let back: TableSnapshot<PodRow> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, snapshot);
        // A view written before the checks reads as one without any.
        let mut older: serde_json::Value = serde_json::from_str(&json).expect("a JSON view");
        older
            .as_object_mut()
            .and_then(|view| view.remove("checks"))
            .expect("the checks are written");
        let back: TableSnapshot<PodRow> =
            serde_json::from_value(older).expect("a view without checks");
        assert_eq!(back.checks, TableChecks::default());
    }
}
