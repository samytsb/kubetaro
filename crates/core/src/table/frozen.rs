//! The frozen order of a table.
//!
//! While a row is selected or checked, or the table is scrolled, the display order does not move:
//! - a row already shown keeps its place, even if its new content would sort elsewhere
//!   or no longer matches the filter;
//! - a new row (or a hidden row that now matches the filter) goes to the end;
//! - a deleted row stays in place, greyed (`deleted: true`);
//! - every row touched this way counts as one pending update ("n updates · R to
//!   reorder") until the next reorder.
//!
//! The shown rows are kept in a persistent vector, updated in place at each delta: the
//! next published view is a cheap clone that shares almost all its memory with the
//! previous one. Freezing takes the vector of the live order as
//! it is, so it does not copy the rows either.

use std::collections::{BTreeSet, HashMap};

use kd_api::ObjectKey;
use rpds::VectorSync;

use super::row::TableRow;

/// The frozen display order and its pending updates.
#[derive(Debug, Clone)]
pub struct FrozenView<R> {
    /// The rows shown, in display order. Rows are only added at the end while frozen.
    rows: VectorSync<R>,
    /// Position of each shown key in `rows`.
    positions: HashMap<ObjectKey, usize>,
    /// Rows changed, added or deleted since the order was frozen.
    pending: BTreeSet<ObjectKey>,
    /// Rows deleted and kept greyed.
    greyed: BTreeSet<ObjectKey>,
}

impl<R: TableRow> FrozenView<R> {
    /// Freezes these rows, in this order (keys must be distinct).
    ///
    /// The rows are shared with the vector given, not copied: only the position of each
    /// key is computed (`O(n)`).
    pub fn new(rows: VectorSync<R>) -> Self {
        let mut positions = HashMap::with_capacity(rows.len());
        for (position, row) in rows.iter().enumerate() {
            positions.insert(row.key().clone(), position);
        }
        FrozenView {
            rows,
            positions,
            pending: BTreeSet::new(),
            greyed: BTreeSet::new(),
        }
    }

    /// The rows shown, in display order (deleted rows included, greyed).
    pub fn rows(&self) -> &VectorSync<R> {
        &self.rows
    }

    /// The keys shown, in display order.
    pub fn keys(&self) -> impl Iterator<Item = &ObjectKey> {
        self.rows.iter().map(|row| row.key())
    }

    /// Whether this key is shown.
    pub fn contains(&self, key: &ObjectKey) -> bool {
        self.positions.contains_key(key)
    }

    /// Position of a shown key.
    pub fn position(&self, key: &ObjectKey) -> Option<usize> {
        self.positions.get(key).copied()
    }

    /// Number of rows waiting for a reorder.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Number of rows shown that are not deleted.
    pub fn live_count(&self) -> usize {
        self.rows.len() - self.greyed.len()
    }

    /// Records that a row was inserted or changed. `matches_filter` tells whether its
    /// new content matches the current filter.
    pub fn note_upsert(&mut self, row: &R, matches_filter: bool) {
        let key = row.key();
        if let Some(position) = self.position(key) {
            // Also brings back in place a row deleted then created again.
            self.rows.set_mut(position, row.clone());
            self.greyed.remove(key);
            self.pending.insert(key.clone());
        } else if matches_filter {
            self.pending.insert(key.clone());
            self.append(row.clone());
        }
    }

    /// Replaces a row already shown, without an update waiting for a reorder.
    pub fn refresh(&mut self, row: &R) {
        if let Some(position) = self.position(row.key())
            && !self.greyed.contains(row.key())
        {
            self.rows.set_mut(position, row.clone());
        }
    }

    /// Records that a row was deleted: a shown row stays in place, greyed.
    pub fn note_removal(&mut self, mut row: R) {
        let Some(position) = self.position(row.key()) else {
            return;
        };
        self.pending.insert(row.key().clone());
        self.greyed.insert(row.key().clone());
        row.mark_deleted();
        self.rows.set_mut(position, row);
    }

    fn append(&mut self, row: R) {
        self.positions.insert(row.key().clone(), self.rows.len());
        self.rows.push_back_mut(row);
    }
}

/// The row to select when the selected row `vanished` from the order: the next row of
/// the old order still shown in the new order, or else the previous one (the vanished
/// row was at the end). If no neighbour survived, the row now at the same position (or
/// the last row); `None` when the new order is empty.
pub fn replacement_selection<R: TableRow>(
    old_view: &FrozenView<R>,
    vanished: &ObjectKey,
    new_view: &FrozenView<R>,
) -> Option<ObjectKey> {
    let old_keys: Vec<&ObjectKey> = old_view.keys().collect();
    let old_position = old_view.position(vanished);
    if let Some(position) = old_position {
        let next = old_keys[position + 1..]
            .iter()
            .find(|key| new_view.contains(key));
        let previous = old_keys[..position]
            .iter()
            .rev()
            .find(|key| new_view.contains(key));
        if let Some(neighbour) = next.or(previous) {
            return Some((*neighbour).clone());
        }
    }
    let last = new_view.rows().len().checked_sub(1)?;
    let fallback = old_position.unwrap_or(0).min(last);
    new_view.rows().get(fallback).map(|row| row.key().clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;
    use kd_api::rows::{PodRow, ReadyCount, Severity};

    fn row(name: &str) -> PodRow {
        PodRow {
            key: ObjectKey::namespaced(Kind::Pod, "default", name),
            ready: ReadyCount::default(),
            status: String::new(),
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

    fn view(names: &[&str]) -> FrozenView<PodRow> {
        let mut rows = VectorSync::new_sync();
        for name in names {
            rows.push_back_mut(row(name));
        }
        FrozenView::new(rows)
    }

    fn pick(old: &[&str], vanished: &str, new: &[&str]) -> Option<String> {
        replacement_selection(&view(old), &row(vanished).key, &view(new)).map(|key| key.name)
    }

    #[test]
    fn next_row_is_selected() {
        assert_eq!(
            pick(&["a", "b", "c"], "b", &["a", "c"]).as_deref(),
            Some("c")
        );
    }

    #[test]
    fn previous_row_is_selected_at_the_end() {
        assert_eq!(
            pick(&["a", "b", "c"], "c", &["a", "b"]).as_deref(),
            Some("b")
        );
    }

    #[test]
    fn neighbours_that_vanished_too_are_skipped() {
        let picked = pick(&["a", "b", "c", "d"], "b", &["d", "a"]);
        assert_eq!(picked.as_deref(), Some("d"));
    }

    #[test]
    fn same_position_when_no_neighbour_survives() {
        let picked = pick(&["a", "b", "c"], "b", &["x", "y", "z"]);
        assert_eq!(picked.as_deref(), Some("y"));
        assert_eq!(pick(&["a", "b", "c"], "c", &["x"]).as_deref(), Some("x"));
    }

    #[test]
    fn empty_order_clears_the_selection() {
        assert_eq!(pick(&["a"], "a", &[]), None);
    }

    #[test]
    fn updates_stay_in_place_and_new_rows_go_to_the_end() {
        let mut frozen = view(&["a", "b"]);
        let mut changed = row("a");
        changed.restarts = 3;
        frozen.note_upsert(&changed, true);
        frozen.note_upsert(&row("c"), true);
        frozen.note_upsert(&row("hidden"), false);
        frozen.note_removal(row("b"));
        let names: Vec<&str> = frozen.keys().map(|key| key.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert_eq!(frozen.rows().get(0).map(|row| row.restarts), Some(3));
        assert_eq!(frozen.rows().get(1).map(|row| row.deleted), Some(true));
        assert_eq!(frozen.pending_count(), 3);
        assert_eq!(frozen.live_count(), 2);
        frozen.note_upsert(&row("b"), true);
        assert_eq!(frozen.live_count(), 3, "b came back in its place");
    }
}
