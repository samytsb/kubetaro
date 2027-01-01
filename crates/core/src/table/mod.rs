//! Tables: rows, filter, sort, freeze and published views; ESO KPIs and segments.
//!
//! The core owns order, filter and freeze: [`Table::snapshot`] gives the immutable view
//! the engine publishes in a [`kd_api::ViewCell`]. Rules:
//! - filter: the search of every list ([`kd_api::search`]: terms ANDed over the name,
//!   the namespace, the status, the cells and the labels, `key=value` for a label; the
//!   ExternalSecrets also by the translated word of their state, sent with the filter),
//!   parsed once per filter change; an optional set of namespaces
//!   ([`Table::set_namespace`]) and a saved view ([`Table::set_view`]): a row is shown
//!   when it matches all three;
//! - view counts: the rows of each saved view among those of the namespaces and the
//!   filter text, kept up to date row by row (a publish never walks the rows for them;
//!   a filter or namespace change counts them again, as it sorts them again);
//! - default sort: severity (highest first), then namespace, then name; a sort by a
//!   column breaks ties with namespace then name, always ascending;
//! - frozen while a row is selected or checked, or the table is scrolled: new rows go to the
//!   end, deleted rows stay greyed (`deleted: true`) until reorder, `pending_updates` counts the updates;
//!   a filter change reorders, and so does a sort change;
//! - if the selected row disappears (filter or delta), the selection moves to the next
//!   row, or to the previous one at the end of the table. A deleted selected row stays
//!   selected, greyed, until the next reorder;
//! - the checked rows ([`Table::check`]) stay checked when the filter hides them; a row that
//!   goes away loses its check;
//! - above 20 changes per second, `highlight_changes` is `false`.
//!
//! Cost of a publish: both orders (live and frozen) are kept in a persistent vector
//! between snapshots, so most snapshots are an `O(1)` clone. Only a live order that a
//! change made stale is sorted again, once per snapshot (see [`Table::snapshot`]). The
//! engine publishes at most once per [`PUBLISH_INTERVAL_MS`] and coalesces the deltas in
//! between.
//!
//! Depends only on [`crate::model`] and `kd-api` (never on decoders or the chain).
//!
//! Files: `row` (filter and column comparisons), `build` (rows from model objects),
//! `checks` (checked rows), `summary` (ESO KPIs and segments), `live` (live order), `frozen` (frozen order),
//! `rate` (change rate), `command` (UI commands and stale commands).

mod build;
mod checks;
mod command;
mod frozen;
mod live;
mod rate;
mod row;
mod summary;

use std::collections::BTreeMap;

use kd_api::search::{SearchQuery, ShownWords};
use kd_api::time::DurationMillis;
use kd_api::view::{
    CheckChange, ListView, NamespaceFilter, SectionFreshness, SortColumn, SortSpec, TableId,
    ViewCounts,
};
use kd_api::{ObjectKey, TableSnapshot, UnixMillis};
use rpds::VectorSync;

pub use build::{
    eso_state_severity, external_secret_row, external_secret_rows, failing_since, pod_row, pod_rows,
};
pub use command::{CommandOutcome, command_table, is_stale_command, is_stale_message};
pub use rate::{ChangeRate, HIGHLIGHT_MAX_CHANGES_PER_SECOND};
pub use row::{TableRow, compare_rows, is_pending_status};
pub use summary::{eso_kpis, eso_segments};

use checks::Checks;
use frozen::{FrozenView, replacement_selection};
use live::LiveOrder;

/// Shortest time between two publishes of one table view by the engine.
///
/// Deltas that arrive in between are applied to the table at once and published
/// together at the end of the interval: a stale live order is then sorted once for all
/// of them (50 ms debounce, so that a burst of watch events is sorted once).
pub const PUBLISH_INTERVAL_MS: DurationMillis = 50;

/// The display order of a table.
#[derive(Debug, Clone)]
enum Order<R> {
    /// Not frozen: the rows that match the filter, sorted.
    Live(LiveOrder<R>),
    /// Frozen while a row is selected or checked, or the table is scrolled.
    Frozen(FrozenView<R>),
}

/// One table: its rows, filter, sort, selection and display order.
#[derive(Debug, Clone)]
pub struct Table<R: TableRow> {
    table: TableId,
    /// Current rows (not deleted), by key.
    rows: BTreeMap<ObjectKey, R>,
    /// The filter as the UI sent it.
    filter: String,
    /// The translated words the list shows, sent with the filter
    /// ([`kd_api::search::ShownWords`]).
    words: ShownWords,
    /// The filter parsed, as the rows match it.
    query: SearchQuery,
    /// The namespaces the rows are limited to, empty for every namespace.
    namespace: NamespaceFilter,
    /// Number of rows per namespace (`""` for cluster-scoped rows), for the choices of
    /// the namespace token (with those of the other lists).
    namespace_counts: BTreeMap<String, u32>,
    /// The saved view the rows are limited to.
    view: ListView,
    /// The rows of each saved view among those of the namespace and the filter text.
    scope_counts: ViewCounts,
    sort: SortSpec,
    selected: Option<ObjectKey>,
    /// The rows checked for a group action, the hidden ones included.
    checks: Checks,
    scrolled: bool,
    /// The rows shown, in display order: [`Order::Frozen`] exactly when
    /// [`Table::is_frozen`] is true.
    order: Order<R>,
    change_rate: ChangeRate,
    highlight_changes: bool,
    sections: Vec<SectionFreshness>,
}

impl<R: TableRow> Table<R> {
    /// An empty table with the default sort.
    pub fn new(table: TableId) -> Self {
        Table {
            table,
            rows: BTreeMap::new(),
            filter: String::new(),
            words: ShownWords::default(),
            query: SearchQuery::default(),
            namespace: NamespaceFilter::all(),
            namespace_counts: BTreeMap::new(),
            view: ListView::All,
            scope_counts: ViewCounts::default(),
            sort: SortSpec::default(),
            selected: None,
            checks: Checks::default(),
            scrolled: false,
            order: Order::Live(LiveOrder::new(VectorSync::new_sync())),
            change_rate: ChangeRate::new(),
            highlight_changes: true,
            sections: Vec::new(),
        }
    }

    /// Which table this is.
    pub fn id(&self) -> TableId {
        self.table
    }

    /// Number of rows before the filter (deleted rows kept greyed are not counted).
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the table has no row.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether the order is frozen (a row is selected or checked, or the table is
    /// scrolled).
    pub fn is_frozen(&self) -> bool {
        self.selected.is_some() || self.scrolled || self.checks.freeze()
    }

    /// The current row of a key (deleted rows are not returned).
    pub fn get(&self, key: &ObjectKey) -> Option<&R> {
        self.rows.get(key)
    }

    /// The current rows in key order (deleted rows kept greyed are not returned).
    pub fn rows_by_key(&self) -> impl Iterator<Item = &R> {
        self.rows.values()
    }

    /// The filter text, as the UI sent it.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The namespaces the rows are limited to, empty for every namespace.
    pub fn namespace(&self) -> &NamespaceFilter {
        &self.namespace
    }

    /// The namespaces that hold rows, sorted (cluster-scoped rows are not counted).
    pub fn namespaces(&self) -> Vec<String> {
        self.namespace_counts
            .keys()
            .filter(|namespace| !namespace.is_empty())
            .cloned()
            .collect()
    }

    /// The saved view the rows are limited to.
    pub fn view(&self) -> ListView {
        self.view
    }

    /// The rows of each saved view among those of the namespace and the filter text.
    pub fn view_counts(&self) -> ViewCounts {
        self.scope_counts
    }

    /// Whether `row` matches the namespace and the filter text (the scope the views are
    /// counted in).
    fn in_scope(&self, row: &R) -> bool {
        self.namespace.allows(row.key().namespace.as_deref()) && row.matches_filter(&self.query)
    }

    /// Whether `row` is shown: it matches the filter text, the namespace and the view.
    fn shows(&self, row: &R) -> bool {
        self.in_scope(row) && row.view_marks().contains(self.view)
    }

    /// Counts the rows of each view again (the scope changed): `O(n)`, as the sort that
    /// follows a filter change.
    fn recount_views(&mut self) {
        let mut counts = ViewCounts::default();
        for row in self.rows.values() {
            if self.in_scope(row) {
                counts.add(row.view_marks());
            }
        }
        self.scope_counts = counts;
    }

    /// The current sort.
    pub fn sort(&self) -> SortSpec {
        self.sort
    }

    /// The selected row, if any.
    pub fn selected(&self) -> Option<&ObjectKey> {
        self.selected.as_ref()
    }

    /// Number of rows waiting for a reorder (0 when the order is not frozen).
    pub fn pending_updates(&self) -> u32 {
        let pending = self.frozen_view().map_or(0, FrozenView::pending_count);
        u32::try_from(pending).unwrap_or(u32::MAX)
    }

    /// Inserts or replaces a row. Returns `false` when the row was already there with
    /// the same content (nothing to publish).
    ///
    /// While frozen, a shown row is updated in place, and a new row goes to the end
    /// when it matches the filter. While live, a row that keeps its place between its
    /// neighbours is updated in place; any other change makes the live order stale.
    pub fn upsert(&mut self, row: R) -> bool {
        let key = row.key().clone();
        let previous = self.rows.get(&key);
        if previous == Some(&row) {
            return false;
        }
        let shown_now = self.shows(&row);
        let shown_before_now = previous.is_some_and(|previous| self.shows(previous));
        let is_new = previous.is_none();
        let mut counts = self.scope_counts;
        if let Some(previous) = previous.filter(|previous| self.in_scope(previous)) {
            counts.remove(previous.view_marks());
        }
        if self.in_scope(&row) {
            counts.add(row.view_marks());
        }
        self.scope_counts = counts;
        let shown_rows_changed = match &mut self.order {
            Order::Live(live) => {
                let shown_before = previous.filter(|_| shown_before_now);
                live.note_upsert(shown_before, &row, shown_now, self.sort);
                shown_before_now != shown_now
            }
            Order::Frozen(frozen) => {
                let before = frozen.live_count();
                frozen.note_upsert(&row, shown_now);
                frozen.live_count() != before
            }
        };
        if shown_rows_changed {
            self.checks.mark_stale();
        }
        if is_new {
            *self
                .namespace_counts
                .entry(namespace_of(&key).to_string())
                .or_default() += 1;
        }
        self.rows.insert(key, row);
        true
    }

    /// Changes a row in place for a number its object does not hold: the CPU and memory it
    /// uses, how full its volume is. `change` must leave the key, the namespace, the filter
    /// and the saved views of the row as they are. Returns whether the row changed.
    ///
    /// In a frozen order this is not a pending update, unless the table is sorted by that
    /// number: the order is then out of date.
    pub fn refresh(&mut self, key: &ObjectKey, change: impl FnOnce(&mut R)) -> bool {
        let Some(previous) = self.rows.get(key) else {
            return false;
        };
        let mut row = previous.clone();
        change(&mut row);
        if *previous == row {
            return false;
        }
        let shown = self.shows(&row);
        match &mut self.order {
            Order::Live(live) => {
                live.note_upsert(shown.then_some(previous), &row, shown, self.sort);
            }
            Order::Frozen(frozen)
                if matches!(
                    self.sort.column,
                    SortColumn::Cpu | SortColumn::Memory | SortColumn::Filled | SortColumn::FullIn
                ) =>
            {
                frozen.note_upsert(&row, shown);
            }
            Order::Frozen(frozen) => frozen.refresh(&row),
        }
        self.rows.insert(key.clone(), row);
        true
    }

    /// Removes a row (kept greyed while the order is frozen) and its check. Returns
    /// whether the row existed.
    pub fn remove(&mut self, key: &ObjectKey) -> bool {
        let Some(row) = self.rows.remove(key) else {
            return false;
        };
        let namespace = namespace_of(key);
        if let Some(count) = self.namespace_counts.get_mut(namespace) {
            *count -= 1;
            if *count == 0 {
                self.namespace_counts.remove(namespace);
            }
        }
        if self.in_scope(&row) {
            self.scope_counts.remove(row.view_marks());
        }
        let shown = self.shows(&row);
        match &mut self.order {
            Order::Live(live) => {
                // A persistent vector cannot remove a row from its middle: a shown row
                // that goes away makes the order stale.
                if shown {
                    live.mark_stale();
                }
            }
            Order::Frozen(frozen) => frozen.note_removal(row),
        }
        self.checks.remove(key);
        self.checks.mark_stale();
        self.sync_freeze();
        true
    }

    /// Sets the filter (reorders). Returns `false` when the text did not change.
    pub fn set_filter(&mut self, text: &str) -> bool {
        self.set_filter_with(text, &ShownWords::default())
    }

    /// Sets the filter of a list that shows translated `words` (the states of the
    /// ExternalSecrets, [`kd_api::search::ShownWords`]; reorders). Returns `false` when
    /// neither the text nor the words changed.
    pub fn set_filter_with(&mut self, text: &str, words: &ShownWords) -> bool {
        if self.filter == text && self.words == *words {
            return false;
        }
        self.filter = text.to_string();
        self.words = words.clone();
        self.query = SearchQuery::parse_with(text, words);
        self.recount_views();
        self.rebuild_order();
        true
    }

    /// Limits the rows to some namespaces, or shows every namespace again with an empty
    /// filter (reorders, like a filter change). Returns `false` when it did not change.
    pub fn set_namespace(&mut self, namespace: NamespaceFilter) -> bool {
        if self.namespace == namespace {
            return false;
        }
        self.namespace = namespace;
        self.recount_views();
        self.rebuild_order();
        true
    }

    /// Limits the rows to a saved view, or shows every row again with
    /// [`ListView::All`] (reorders, like a filter change). The counts of the views do not
    /// change. Returns `false` when it did not change.
    pub fn set_view(&mut self, view: ListView) -> bool {
        if self.view == view {
            return false;
        }
        self.view = view;
        self.rebuild_order();
        true
    }

    /// Sets the sort (reorders). Returns `false` when the sort did not change.
    pub fn set_sort(&mut self, sort: SortSpec) -> bool {
        if self.sort == sort {
            return false;
        }
        self.sort = sort;
        self.rebuild_order();
        true
    }

    /// Selects a row or clears the selection. A selection freezes the order; clearing
    /// it unfreezes the order unless the table is scrolled.
    ///
    /// Selecting a key that is not shown (filtered out, or gone) is ignored. Returns
    /// whether the selection changed.
    pub fn select(&mut self, key: Option<ObjectKey>) -> bool {
        if self.selected == key {
            return false;
        }
        let hidden = key.as_ref().is_some_and(|wanted| !self.is_shown(wanted));
        if hidden {
            return false;
        }
        self.selected = key;
        self.sync_freeze();
        true
    }

    /// Changes the rows checked for a group action (`checks.rs`). Only a row shown and not
    /// deleted can be checked. A check freezes the order, as a selection does.
    ///
    /// Returns whether a view must be published: always when `serial` is newer than the
    /// ones seen, even if no key changed (the UI waits for its serial).
    pub fn check(&mut self, serial: u64, change: &CheckChange) -> bool {
        let newer = self.checks.note_serial(serial);
        let mut changed = false;
        match change {
            CheckChange::Check { keys } => {
                for key in keys {
                    if self.rows.contains_key(key) && self.is_shown(key) {
                        changed |= self.checks.insert(key);
                    }
                }
            }
            CheckChange::Uncheck { keys } => {
                for key in keys {
                    changed |= self.checks.remove(key);
                }
            }
            CheckChange::Shown { checked: true } => {
                for row in self.shown_rows().iter() {
                    if self.rows.contains_key(row.key()) {
                        changed |= self.checks.insert(row.key());
                    }
                }
            }
            CheckChange::Shown { checked: false } => {
                for key in self.checks.keys().clone().iter() {
                    if self.is_shown(key) {
                        changed |= self.checks.remove(key);
                    }
                }
            }
            CheckChange::Clear => changed = self.checks.clear(),
        }
        if changed {
            self.checks.settle();
            self.sync_freeze();
        }
        newer || changed
    }

    /// Unchecks these rows: the object of a key was replaced by another one, or a group
    /// action was accepted for it. Returns whether one was checked.
    pub fn uncheck(&mut self, keys: &[ObjectKey]) -> bool {
        let mut changed = false;
        for key in keys {
            changed |= self.checks.remove(key);
        }
        if changed {
            self.sync_freeze();
        }
        changed
    }

    /// Unchecks everything. Returns whether something was checked.
    pub fn clear_checks(&mut self) -> bool {
        let changed = self.checks.clear();
        if changed {
            self.sync_freeze();
        }
        changed
    }

    /// The checked rows in the order of the list, then the hidden ones by key.
    pub fn checked(&self) -> Vec<ObjectKey> {
        let (mut shown, hidden): (Vec<&ObjectKey>, Vec<&ObjectKey>) = self
            .checks
            .keys()
            .iter()
            .partition(|key| self.is_shown(key));
        match &self.order {
            Order::Frozen(frozen) => shown.sort_by_key(|key| frozen.position(key)),
            // Checks carried over from another scope, while the rows are read.
            Order::Live(_) => {
                shown.sort_by(|first, second| match (self.get(first), self.get(second)) {
                    (Some(first), Some(second)) => compare_rows(first, second, self.sort),
                    _ => first.cmp(second),
                });
            }
        }
        shown.into_iter().chain(hidden).cloned().collect()
    }

    /// Takes the checks of `previous`, the table of the same kind in another scope of
    /// namespaces, with their serial. They freeze the order once
    /// [`Table::settle_checks`] says the rows are read.
    pub fn carry_checks(&mut self, previous: &Table<R>) {
        self.checks = previous.checks.clone().carried_over();
    }

    /// The rows of the namespaces `listed` allows are all read: a checked key of these
    /// namespaces without a row is an object that is gone, and loses its check. The ones
    /// of other namespaces stay, hidden. Returns whether a check went away.
    pub fn settle_checks(&mut self, listed: &NamespaceFilter) -> bool {
        let mut changed = false;
        for key in self.checks.keys().clone().iter() {
            if !self.rows.contains_key(key) && listed.allows(key.namespace.as_deref()) {
                changed |= self.checks.remove(key);
            }
        }
        self.checks.settle();
        self.sync_freeze();
        changed
    }

    /// Records whether the table is scrolled away from its top. A scrolled table
    /// freezes the order. Returns whether the state changed.
    pub fn set_scrolled(&mut self, scrolled: bool) -> bool {
        if self.scrolled == scrolled {
            return false;
        }
        self.scrolled = scrolled;
        self.sync_freeze();
        true
    }

    /// Applies the pending updates ("R to reorder"): the frozen order is computed again,
    /// greyed rows go away, and the selection moves if its row went away. Returns
    /// `false` when there was nothing to apply.
    pub fn reorder(&mut self) -> bool {
        if self.pending_updates() == 0 {
            return false;
        }
        self.rebuild_order();
        true
    }

    /// Records `count` row changes at `now`, for the highlight rule. The
    /// engine calls it at each publish, with `count: 0` when nothing changed, so that
    /// old changes expire.
    pub fn note_changes(&mut self, count: u32, now: UnixMillis) {
        self.change_rate.record(count, now);
        self.highlight_changes = self.change_rate.allows_highlight();
    }

    /// Sets the section headers (freshness and undecoded counts per scope).
    pub fn set_sections(&mut self, sections: Vec<SectionFreshness>) {
        self.sections = sections;
    }

    /// The immutable view to publish.
    ///
    /// It takes `&mut self` because a stale live order is sorted again here. Cost
    /// (release build, 50,000 rows, measured by the `bench_fifty_thousand_row_view`
    /// test of `tests/engine/table_view.rs`):
    /// - a frozen order, or a live order that only had updates in place since the last
    ///   snapshot: an `O(1)` clone of the persistent vector, which shares its memory
    ///   with the previous view (about 1.5 µs per update and view);
    /// - a live order made stale by a row added, removed or moved, or by a filter or
    ///   sort change: `O(n log n)` for the sort plus one clone per shown row (about
    ///   10 ms). All the changes made since the last snapshot cost this once.
    ///
    /// So the engine does not publish after every delta: it applies the deltas as they
    /// come and publishes at most once per [`PUBLISH_INTERVAL_MS`].
    pub fn snapshot(&mut self, context_gen: u64, view_gen: u64) -> TableSnapshot<R> {
        let rows = self.shown_rows();
        let checks = self.published_checks(&rows);
        let greyed = self
            .frozen_view()
            .map_or(0, |frozen| rows.len() - frozen.live_count());
        TableSnapshot {
            context_gen,
            view_gen,
            table: self.table,
            rows,
            unfiltered_count: u32::try_from(self.rows.len()).unwrap_or(u32::MAX),
            greyed: u32::try_from(greyed).unwrap_or(u32::MAX),
            filter: self.filter.clone(),
            namespace: self.namespace.clone(),
            namespaces: self.namespaces(),
            view: self.view,
            view_counts: self.scope_counts,
            sort: self.sort,
            selected: self.selected.clone(),
            checks,
            frozen: self.is_frozen(),
            pending_updates: self.pending_updates(),
            highlight_changes: self.highlight_changes,
            sections: self.sections.clone(),
        }
    }

    /// The checks of the next view, given the rows it shows. The counting is `O(checked)`,
    /// only after a change that can move the numbers.
    fn published_checks(&mut self, shown: &VectorSync<R>) -> kd_api::view::TableChecks {
        let shown_rows = match &self.order {
            Order::Frozen(frozen) => frozen.live_count(),
            Order::Live(_) => shown.len(),
        };
        let mut checks = std::mem::take(&mut self.checks);
        let published = checks.publish(shown_rows, |key| self.is_shown(key));
        self.checks = checks;
        published
    }

    /// The frozen order, if the order is frozen.
    fn frozen_view(&self) -> Option<&FrozenView<R>> {
        match &self.order {
            Order::Frozen(frozen) => Some(frozen),
            Order::Live(_) => None,
        }
    }

    /// The rows shown, in display order, as a persistent vector.
    ///
    /// Both orders are kept up to date at each change, so this is an `O(1)` clone,
    /// except for a stale live order, which is sorted again first.
    fn shown_rows(&mut self) -> VectorSync<R> {
        let current = match &self.order {
            Order::Frozen(frozen) => Some(frozen.rows()),
            Order::Live(live) => live.rows(),
        };
        if let Some(rows) = current {
            return rows.clone();
        }
        let rows = self.sorted_rows();
        self.order = Order::Live(LiveOrder::new(rows.clone()));
        rows
    }

    /// Whether a key is shown in the current order.
    fn is_shown(&self, key: &ObjectKey) -> bool {
        match &self.order {
            Order::Frozen(frozen) => frozen.contains(key),
            Order::Live(_) => self.rows.get(key).is_some_and(|row| self.shows(row)),
        }
    }

    /// The rows that match the filter, sorted, in a new persistent vector: `O(n log n)`
    /// for the sort plus one clone per row shown. Only done when the order must be
    /// built again.
    fn sorted_rows(&self) -> VectorSync<R> {
        let mut matching: Vec<&R> = self.rows.values().filter(|row| self.shows(row)).collect();
        // Keys are distinct, so no two rows compare equal: an unstable sort gives the
        // same order as a stable one, and it is faster.
        matching.sort_unstable_by(|first, second| compare_rows(*first, *second, self.sort));
        let mut sorted = VectorSync::new_sync();
        for row in matching {
            sorted.push_back_mut(row.clone());
        }
        sorted
    }

    /// Freezes or unfreezes the order to match [`Table::is_frozen`].
    fn sync_freeze(&mut self) {
        let order_is_frozen = matches!(self.order, Order::Frozen(_));
        if self.is_frozen() && !order_is_frozen {
            // The frozen order starts as the live order shows it (shared, not copied).
            let rows = self.shown_rows();
            self.order = Order::Frozen(FrozenView::new(rows));
        } else if !self.is_frozen() && order_is_frozen {
            // Unfreezing drops greyed rows and pending updates: the live order is sorted
            // again at the next snapshot.
            self.order = Order::Live(LiveOrder::stale());
        }
    }

    /// Computes the order again (filter or sort change, reorder).
    ///
    /// A live order is only marked stale: the next snapshot sorts it. A frozen order is
    /// computed now, because the selection may have to move.
    fn rebuild_order(&mut self) {
        self.checks.mark_stale();
        match &mut self.order {
            Order::Live(live) => live.mark_stale(),
            Order::Frozen(_) => self.rebuild_frozen_order(),
        }
    }

    /// Computes the frozen order again and moves the selection if its row is no longer
    /// shown. If nothing is selected any more, nothing is checked and the table is not
    /// scrolled, the order becomes live.
    fn rebuild_frozen_order(&mut self) {
        let new_view = FrozenView::new(self.sorted_rows());
        if let (Order::Frozen(old_view), Some(selected)) = (&self.order, &self.selected)
            && !new_view.contains(selected)
        {
            self.selected = replacement_selection(old_view, selected, &new_view);
        }
        self.order = Order::Frozen(new_view);
        self.sync_freeze();
    }
}

/// The namespace of a key, `""` for a cluster-scoped object.
fn namespace_of(key: &ObjectKey) -> &str {
    key.namespace.as_deref().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::rows::{PodRow, ReadyCount, Severity};
    use kd_api::view::{SortColumn, SortDirection};
    use kd_api::{CommandMessage, Generation, Kind};

    /// Keys in namespace `ns`, which no one-letter filter of these tests matches.
    fn key(name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::Pod, "ns", name)
    }

    fn pod(name: &str, severity: Severity) -> PodRow {
        PodRow {
            key: key(name),
            ready: ReadyCount { ready: 1, total: 1 },
            status: "Running".to_string(),
            severity,
            restarts: 0,
            last_restart_at: None,
            node: None,
            created_at: 0,
            labels: Default::default(),
            meters: Default::default(),
            deleted: false,
        }
    }

    /// A table with rows a..e, all healthy: the order is by name.
    fn table_a_to_e() -> Table<PodRow> {
        let mut table = Table::new(TableId::Pods);
        for name in ["c", "a", "e", "b", "d"] {
            table.upsert(pod(name, Severity::Healthy));
        }
        table
    }

    fn names(table: &mut Table<PodRow>) -> Vec<String> {
        let view = table.snapshot(1, 1);
        view.rows.iter().map(|row| row.key.name.clone()).collect()
    }

    fn selected_name(table: &Table<PodRow>) -> Option<&str> {
        table.selected().map(|key| key.name.as_str())
    }

    #[test]
    fn default_sort_puts_the_highest_severity_first() {
        let mut table = table_a_to_e();
        table.upsert(pod("d", Severity::Failing));
        table.upsert(pod("b", Severity::Warning));
        assert_eq!(names(&mut table), ["d", "b", "a", "c", "e"]);
    }

    #[test]
    fn live_changes_after_a_snapshot_keep_the_order_right() {
        let mut table = table_a_to_e();
        assert_eq!(names(&mut table), ["a", "b", "c", "d", "e"]);
        // An update in place: c restarts.
        let mut restarted = pod("c", Severity::Healthy);
        restarted.restarts = 3;
        table.upsert(restarted);
        let view = table.snapshot(1, 2);
        assert_eq!(view.rows.get(2).map(|row| row.restarts), Some(3));
        // Updates that move rows: d fails, b warns.
        table.upsert(pod("d", Severity::Failing));
        table.upsert(pod("b", Severity::Warning));
        assert_eq!(names(&mut table), ["d", "b", "a", "c", "e"]);
        // A removal and an insertion.
        table.remove(&key("a"));
        table.upsert(pod("0", Severity::Healthy));
        assert_eq!(names(&mut table), ["d", "b", "0", "c", "e"]);
    }

    #[test]
    fn unchanged_upsert_is_ignored() {
        let mut table = table_a_to_e();
        assert!(!table.upsert(pod("a", Severity::Healthy)));
        assert!(table.upsert(pod("a", Severity::Failing)));
    }

    #[test]
    fn selecting_a_hidden_row_is_ignored() {
        let mut table = table_a_to_e();
        table.set_filter("a");
        assert!(!table.select(Some(key("b"))));
        assert!(!table.select(Some(key("missing"))));
        assert!(table.select(Some(key("a"))));
    }

    #[test]
    fn filtering_out_the_last_selected_row_selects_the_previous_one() {
        let mut table = table_a_to_e();
        table.select(Some(key("e")));
        table.set_filter("a");
        assert_eq!(names(&mut table), ["a"]);
        assert_eq!(selected_name(&table), Some("a"));
    }

    #[test]
    fn filter_that_hides_everything_clears_the_selection_and_unfreezes() {
        let mut table = table_a_to_e();
        table.select(Some(key("c")));
        table.set_filter("nothing-matches");
        assert_eq!(table.selected(), None);
        assert!(!table.is_frozen());
        assert!(names(&mut table).is_empty());
    }

    #[test]
    fn clearing_the_selection_unfreezes_and_applies_updates() {
        let mut table = table_a_to_e();
        table.select(Some(key("c")));
        table.upsert(pod("e", Severity::Failing));
        assert_eq!(names(&mut table), ["a", "b", "c", "d", "e"]);
        assert_eq!(table.pending_updates(), 1);
        table.select(None);
        assert!(!table.is_frozen());
        assert_eq!(table.pending_updates(), 0);
        assert_eq!(names(&mut table), ["e", "a", "b", "c", "d"]);
    }

    #[test]
    fn scrolling_freezes_without_a_selection() {
        let mut table = table_a_to_e();
        assert!(table.set_scrolled(true));
        assert!(table.is_frozen());
        table.upsert(pod("0-new", Severity::Healthy));
        assert_eq!(names(&mut table), ["a", "b", "c", "d", "e", "0-new"]);
        assert!(table.set_scrolled(false));
        assert_eq!(names(&mut table), ["0-new", "a", "b", "c", "d", "e"]);
    }

    #[test]
    fn sort_change_reorders_a_frozen_table() {
        let mut table = table_a_to_e();
        table.select(Some(key("b")));
        table.remove(&key("a"));
        let by_name_descending = SortSpec {
            column: SortColumn::Name,
            direction: SortDirection::Descending,
        };
        assert!(table.set_sort(by_name_descending));
        assert_eq!(names(&mut table), ["e", "d", "c", "b"]);
        assert_eq!(table.pending_updates(), 0);
        assert_eq!(selected_name(&table), Some("b"));
        assert!(!table.set_sort(by_name_descending));
    }

    #[test]
    fn reorder_without_pending_updates_does_nothing() {
        let mut table = table_a_to_e();
        assert!(!table.reorder());
        table.set_scrolled(true);
        assert!(!table.reorder());
    }

    #[test]
    fn highlight_follows_the_change_rate() {
        let mut table = table_a_to_e();
        assert!(table.snapshot(1, 1).highlight_changes);
        table.note_changes(21, 1_000);
        assert!(!table.snapshot(1, 2).highlight_changes);
        table.note_changes(0, 2_000);
        assert!(table.snapshot(1, 3).highlight_changes);
    }

    #[test]
    fn stale_commands_are_ignored() {
        let mut table = table_a_to_e();
        let select_b = |context_gen, view_gen| CommandMessage {
            generation: Generation {
                context_gen,
                view_gen,
            },
            body: kd_api::Command::Select {
                table: TableId::Pods,
                key: Some(key("b")),
            },
        };
        // Another context.
        assert_eq!(
            table.handle_command(&select_b(1, 4), 2, 5),
            CommandOutcome::Stale
        );
        // A view that was never published.
        assert_eq!(
            table.handle_command(&select_b(2, 6), 2, 5),
            CommandOutcome::Stale
        );
        assert_eq!(table.selected(), None);
        assert!(!table.is_frozen());
        // An older view of the current context: rows are named by key, it applies.
        assert_eq!(
            table.handle_command(&select_b(2, 3), 2, 5),
            CommandOutcome::Applied
        );
        assert_eq!(selected_name(&table), Some("b"));
        assert_eq!(
            table.handle_command(&select_b(2, 5), 2, 5),
            CommandOutcome::Unchanged
        );
    }

    #[test]
    fn commands_for_another_table_are_not_applied() {
        let mut table = table_a_to_e();
        let command = kd_api::Command::SetFilter {
            table: TableId::ExternalSecrets,
            text: "a".to_string(),
            words: ShownWords::default(),
        };
        assert_eq!(table.apply_command(&command), CommandOutcome::OtherTable);
        let chain = kd_api::Command::RequestChain { start: key("a") };
        assert_eq!(table.apply_command(&chain), CommandOutcome::OtherTable);
        assert_eq!(table.filter(), "");
    }

    #[test]
    fn a_namespace_limits_the_rows_with_the_filter() {
        let in_namespace = |namespace: &str, name: &str| PodRow {
            key: ObjectKey::namespaced(Kind::Pod, namespace, name),
            ..pod(name, Severity::Healthy)
        };
        let mut table = Table::new(TableId::Pods);
        for (namespace, name) in [("web", "a"), ("payments", "b"), ("web", "c"), ("data", "d")] {
            table.upsert(in_namespace(namespace, name));
        }
        assert_eq!(table.namespaces(), vec!["data", "payments", "web"]);

        assert!(table.set_namespace(NamespaceFilter::one("web")));
        assert!(!table.set_namespace(NamespaceFilter::one("web")));
        assert_eq!(names(&mut table), vec!["a", "c"]);
        let view = table.snapshot(1, 2);
        assert_eq!(view.namespace, NamespaceFilter::one("web"));
        assert_eq!(view.unfiltered_count, 4);
        assert_eq!(view.namespaces, vec!["data", "payments", "web"]);

        // With the filter text: both must match.
        table.set_filter("c");
        assert_eq!(names(&mut table), vec!["c"]);
        table.set_filter("");

        // A row of another namespace never shows; one of this namespace does.
        table.upsert(in_namespace("payments", "e"));
        table.upsert(in_namespace("web", "f"));
        assert_eq!(names(&mut table), vec!["a", "c", "f"]);

        // The last row of a namespace takes it out of the choices.
        table.remove(&ObjectKey::namespaced(Kind::Pod, "data", "d"));
        assert_eq!(table.namespaces(), vec!["payments", "web"]);

        // Two namespaces: the rows of both, and the views counted in both.
        assert!(table.set_namespace(NamespaceFilter::from_names(["web", "payments"])));
        assert_eq!(names(&mut table).len(), 5);
        assert!(table.set_namespace(NamespaceFilter::from_names(["web", "data"])));
        assert_eq!(names(&mut table), vec!["a", "c", "f"]);

        // An empty filter is every namespace.
        assert!(table.set_namespace(NamespaceFilter::one(String::new())));
        assert!(table.namespace().is_all());
        assert_eq!(names(&mut table).len(), 5);
    }

    #[test]
    fn a_view_limits_the_rows_and_every_view_is_counted() {
        let restarted = |name: &str, severity: Severity, restarts: u32| PodRow {
            restarts,
            ..pod(name, severity)
        };
        let pending = |name: &str| PodRow {
            status: "ContainerCreating".to_string(),
            ..pod(name, Severity::Progressing)
        };
        let mut table = Table::new(TableId::Pods);
        table.upsert(restarted("a", Severity::Failing, 4));
        table.upsert(pod("b", Severity::Healthy));
        table.upsert(pending("c"));
        table.upsert(restarted("d", Severity::Healthy, 1));
        let counts = table.snapshot(1, 1).view_counts;
        assert_eq!(counts.get(ListView::All), 4);
        assert_eq!(counts.get(ListView::Failing), 1);
        assert_eq!(counts.get(ListView::Pending), 1);
        assert_eq!(counts.get(ListView::Restarting), 2);

        assert!(table.set_view(ListView::Restarting));
        assert!(!table.set_view(ListView::Restarting));
        assert_eq!(names(&mut table), ["a", "d"]);
        let view = table.snapshot(1, 2);
        assert_eq!(view.view, ListView::Restarting);
        assert_eq!(view.unfiltered_count, 4);
        assert_eq!(
            view.view_counts, counts,
            "a view does not change the counts"
        );

        // Row by row: a Pod that starts failing joins the view and its count, one that
        // goes away leaves both.
        table.upsert(restarted("b", Severity::Failing, 2));
        table.remove(&key("d"));
        assert_eq!(names(&mut table), ["a", "b"]);
        let counts = table.view_counts();
        assert_eq!(counts.get(ListView::All), 3);
        assert_eq!(counts.get(ListView::Failing), 2);
        assert_eq!(counts.get(ListView::Restarting), 2);

        // The counts follow the filter text and the namespace, the view aside.
        table.set_filter("b");
        assert_eq!(table.view_counts().get(ListView::All), 1);
        assert_eq!(table.view_counts().get(ListView::Failing), 1);
        assert_eq!(table.view_counts().get(ListView::Pending), 0);
        table.set_filter("");
        table.set_namespace(NamespaceFilter::one("elsewhere"));
        assert_eq!(table.view_counts(), ViewCounts::default());
        table.set_namespace(NamespaceFilter::all());
        assert_eq!(table.view_counts().get(ListView::All), 3);

        // An empty view keeps its tab: no row, the selection cleared.
        table.select(Some(key("a")));
        assert!(table.set_view(ListView::Pending));
        assert_eq!(names(&mut table), ["c"]);
        assert_eq!(selected_name(&table), Some("c"));
        table.remove(&key("c"));
        table.set_view(ListView::Late);
        assert!(names(&mut table).is_empty());
        assert_eq!(table.selected(), None);
        assert!(table.set_view(ListView::All));
        assert_eq!(names(&mut table).len(), 2);
    }

    #[test]
    fn a_pod_is_pending_while_it_starts() {
        assert!(super::row::is_pending_status("Pending"));
        assert!(super::row::is_pending_status("ContainerCreating"));
        assert!(super::row::is_pending_status("Init:0/2"));
        assert!(super::row::is_pending_status("SchedulingGated"));
        assert!(!super::row::is_pending_status("Init:CrashLoopBackOff"));
        assert!(!super::row::is_pending_status("Running"));
        assert!(!super::row::is_pending_status("Terminating"));
    }

    #[test]
    fn a_namespace_that_hides_the_selection_moves_it() {
        let in_namespace = |namespace: &str, name: &str| PodRow {
            key: ObjectKey::namespaced(Kind::Pod, namespace, name),
            ..pod(name, Severity::Healthy)
        };
        let mut table = Table::new(TableId::Pods);
        for (namespace, name) in [("web", "a"), ("payments", "b"), ("web", "c")] {
            table.upsert(in_namespace(namespace, name));
        }
        table.snapshot(1, 1);
        table.select(Some(ObjectKey::namespaced(Kind::Pod, "payments", "b")));
        assert!(table.set_namespace(NamespaceFilter::one("web")));
        assert_eq!(names(&mut table), vec!["a", "c"]);
        assert!(matches!(selected_name(&table), Some("a" | "c")));
    }

    fn check(table: &mut Table<PodRow>, serial: u64, names: &[&str]) -> bool {
        let keys = names.iter().map(|name| key(name)).collect();
        table.check(serial, &CheckChange::Check { keys })
    }

    fn checked(table: &Table<PodRow>) -> Vec<String> {
        table.checked().into_iter().map(|key| key.name).collect()
    }

    #[test]
    fn a_check_follows_a_filter_and_comes_back_with_it() {
        let mut table = table_a_to_e();
        assert!(check(&mut table, 1, &["d", "b", "gone"]));
        let view = table.snapshot(1, 1);
        assert_eq!(view.checks.serial, 1);
        assert_eq!(view.checks.hidden, 0);
        assert!(!view.checks.all_shown);
        assert_eq!(
            checked(&table),
            ["b", "d"],
            "a key without a row is ignored"
        );

        table.set_filter("b");
        let view = table.snapshot(1, 2);
        assert_eq!((view.checks.hidden, view.checks.all_shown), (1, true));
        assert_eq!(view.checks.keys.size(), 2);
        assert_eq!(checked(&table), ["b", "d"], "the hidden ones come last");
        // A hidden row cannot be checked.
        assert!(check(&mut table, 2, &["a"]));
        assert_eq!(checked(&table), ["b", "d"]);

        table.set_filter("");
        assert_eq!(table.snapshot(1, 3).checks.hidden, 0);
        table.set_sort(SortSpec {
            column: SortColumn::Name,
            direction: SortDirection::Descending,
        });
        assert_eq!(checked(&table), ["d", "b"], "the order of the list");
    }

    #[test]
    fn every_row_shown_is_checked_and_hidden_checks_stay() {
        let mut table = table_a_to_e();
        check(&mut table, 1, &["a"]);
        table.set_filter("b");
        table.check(2, &CheckChange::Shown { checked: true });
        let view = table.snapshot(1, 1);
        assert!(view.checks.all_shown);
        assert_eq!((view.checks.keys.size(), view.checks.hidden), (2, 1));
        table.check(3, &CheckChange::Shown { checked: false });
        assert_eq!(checked(&table), ["a"]);
        table.set_filter("");
        table.check(4, &CheckChange::Shown { checked: true });
        assert!(table.snapshot(1, 2).checks.all_shown);
        // A new row at the end of the frozen order is shown and not checked.
        table.upsert(pod("0", Severity::Healthy));
        assert!(!table.snapshot(1, 3).checks.all_shown);
        table.check(5, &CheckChange::Clear);
        assert!(checked(&table).is_empty());
        assert!(!table.snapshot(1, 4).checks.all_shown);
    }

    #[test]
    fn a_checked_table_is_frozen_and_thaws_with_the_last_check() {
        let mut table = table_a_to_e();
        check(&mut table, 1, &["b", "d"]);
        assert!(table.is_frozen());
        table.upsert(pod("0", Severity::Failing));
        assert_eq!(names(&mut table), ["a", "b", "c", "d", "e", "0"]);

        // A row that goes away stays greyed and loses its check. It cannot be checked.
        table.remove(&key("b"));
        assert_eq!(names(&mut table), ["a", "b", "c", "d", "e", "0"]);
        assert_eq!(checked(&table), ["d"]);
        check(&mut table, 2, &["b"]);
        assert_eq!(checked(&table), ["d"]);
        table.check(3, &CheckChange::Shown { checked: true });
        assert_eq!(checked(&table), ["a", "c", "d", "e", "0"]);
        assert!(
            table.snapshot(1, 1).checks.all_shown,
            "a greyed row does not count"
        );

        // The accepted rows of a group are unchecked in one go.
        let done: Vec<ObjectKey> = table.checked();
        assert!(table.uncheck(&done));
        assert!(!table.uncheck(&done));
        assert!(!table.is_frozen());
        assert_eq!(names(&mut table), ["0", "a", "c", "d", "e"]);
    }

    #[test]
    fn a_change_that_changes_nothing_still_publishes_its_serial() {
        let mut table = table_a_to_e();
        assert!(check(&mut table, 1, &["gone"]));
        assert_eq!(table.snapshot(1, 1).checks.serial, 1);
        assert!(!table.is_frozen());
        assert!(table.check(2, &CheckChange::Clear));
        assert_eq!(table.snapshot(1, 2).checks.serial, 2);
        assert!(
            !table.check(2, &CheckChange::Clear),
            "nothing new to publish"
        );
    }
}
