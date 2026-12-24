//! The live order of a table: what it shows while the order is not frozen.
//!
//! The rows that match the filter, sorted, are kept in a persistent vector between two
//! snapshots. Publishing the order is then a cheap clone that shares its memory with the
//! previous view:
//! - an update that keeps the row between its two neighbours (a restart count, a status
//!   of the same severity: the common case) replaces the row in place, in `O(log n)`;
//! - any other change (a row added or removed, a row moved by its new content, a filter
//!   or sort change) marks the order stale. The table sorts the rows again at its next
//!   snapshot, once for all the changes made since the previous snapshot.

use std::cmp::Ordering;

use kd_api::view::SortSpec;
use rpds::VectorSync;

use super::row::{TableRow, compare_rows};

/// The rows that match the filter, in sort order, or nothing when they must be sorted
/// again (stale).
///
/// Invariant: when not stale, `rows` holds exactly the rows of the table that match the
/// filter, with their current content, sorted with [`compare_rows`] and the table sort.
#[derive(Debug, Clone)]
pub struct LiveOrder<R> {
    /// The sorted rows; `None` when the order is stale.
    rows: Option<VectorSync<R>>,
}

impl<R: TableRow> LiveOrder<R> {
    /// An order made of these rows, which must already be sorted and filtered.
    pub fn new(rows: VectorSync<R>) -> Self {
        LiveOrder { rows: Some(rows) }
    }

    /// An order that must be built again before it is shown.
    pub fn stale() -> Self {
        LiveOrder { rows: None }
    }

    /// The sorted rows, or `None` when the order is stale.
    pub fn rows(&self) -> Option<&VectorSync<R>> {
        self.rows.as_ref()
    }

    /// Marks the order stale (and frees its rows): the next snapshot builds it again.
    pub fn mark_stale(&mut self) {
        self.rows = None;
    }

    /// Records that `row` was inserted or replaced a previous content.
    ///
    /// - `shown_before`: the previous content of the row, when it matched the filter
    ///   (it is then in the order); `None` for a new row or a row that was hidden.
    /// - `shown_now`: whether the new content matches the filter.
    ///
    /// A row that stays shown and still fits between its neighbours is replaced in
    /// place. Every other change marks the order stale.
    pub fn note_upsert(
        &mut self,
        shown_before: Option<&R>,
        row: &R,
        shown_now: bool,
        sort: SortSpec,
    ) {
        let Some(rows) = &mut self.rows else {
            // Already stale: the next build sees the new content anyway.
            return;
        };
        let still_valid = match (shown_before, shown_now) {
            // Hidden before and after: the order does not change.
            (None, false) => true,
            (Some(previous), true) => replace_in_place(rows, previous, row, sort),
            // The row appears or disappears: the order must be built again.
            (None, true) | (Some(_), false) => false,
        };
        if !still_valid {
            self.mark_stale();
        }
    }
}

/// Replaces `previous` by `row` at the same position when `row` still sorts between the
/// neighbours of that position. Returns `false` (nothing changed) when `previous` is
/// not found or when `row` must move.
fn replace_in_place<R: TableRow>(
    rows: &mut VectorSync<R>,
    previous: &R,
    row: &R,
    sort: SortSpec,
) -> bool {
    let Some(position) = position_of(rows, previous, sort) else {
        return false;
    };
    if !fits_at(rows, position, row, sort) {
        return false;
    }
    rows.set_mut(position, row.clone())
}

/// The position of `row` in sorted `rows`, by binary search (`O(log n)` comparisons).
///
/// `row` must have the content it has in `rows`: [`compare_rows`] ends with the key, so
/// it says `Equal` only for the row itself.
fn position_of<R: TableRow>(rows: &VectorSync<R>, row: &R, sort: SortSpec) -> Option<usize> {
    let mut low = 0;
    let mut high = rows.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let candidate = rows.get(middle)?;
        match compare_rows(candidate, row, sort) {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => return Some(middle),
        }
    }
    None
}

/// Whether `row` sorts after the row before `position` and before the row after it, so
/// that it can take `position` without breaking the order.
fn fits_at<R: TableRow>(rows: &VectorSync<R>, position: usize, row: &R, sort: SortSpec) -> bool {
    let row_before = position.checked_sub(1).and_then(|before| rows.get(before));
    let row_after = rows.get(position + 1);
    let after_row_before =
        row_before.is_none_or(|before| compare_rows(before, row, sort) == Ordering::Less);
    let before_row_after =
        row_after.is_none_or(|after| compare_rows(row, after, sort) == Ordering::Less);
    after_row_before && before_row_after
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::rows::{PodRow, ReadyCount, Severity};
    use kd_api::{Kind, ObjectKey};

    fn row(name: &str, severity: Severity) -> PodRow {
        PodRow {
            key: ObjectKey::namespaced(Kind::Pod, "ns", name),
            ready: ReadyCount::default(),
            status: String::new(),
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

    /// An order of healthy rows, sorted by name (the default sort breaks ties by name).
    fn order(names: &[&str]) -> LiveOrder<PodRow> {
        let mut rows = VectorSync::new_sync();
        for name in names {
            rows.push_back_mut(row(name, Severity::Healthy));
        }
        LiveOrder::new(rows)
    }

    fn names(order: &LiveOrder<PodRow>) -> Option<Vec<String>> {
        let rows = order.rows()?;
        Some(rows.iter().map(|row| row.key.name.clone()).collect())
    }

    #[test]
    fn every_row_is_found_by_binary_search() {
        let order = order(&["a", "b", "c", "d", "e"]);
        let rows = order.rows().expect("built");
        for (position, name) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            let found = position_of(rows, &row(name, Severity::Healthy), SortSpec::default());
            assert_eq!(found, Some(position), "{name}");
        }
        let missing = position_of(rows, &row("bb", Severity::Healthy), SortSpec::default());
        assert_eq!(missing, None);
    }

    #[test]
    fn update_that_keeps_its_place_is_replaced_in_place() {
        let mut order = order(&["a", "b", "c"]);
        let mut restarted = row("b", Severity::Healthy);
        restarted.restarts = 7;
        let previous = row("b", Severity::Healthy);
        order.note_upsert(Some(&previous), &restarted, true, SortSpec::default());
        assert_eq!(
            names(&order),
            Some(vec!["a".into(), "b".into(), "c".into()])
        );
        let rows = order.rows().expect("still built");
        assert_eq!(rows.get(1).map(|row| row.restarts), Some(7));
    }

    #[test]
    fn update_that_moves_the_row_marks_the_order_stale() {
        let mut order = order(&["a", "b", "c"]);
        let previous = row("c", Severity::Healthy);
        let failing = row("c", Severity::Failing);
        order.note_upsert(Some(&previous), &failing, true, SortSpec::default());
        assert_eq!(names(&order), None);
    }

    #[test]
    fn first_and_last_rows_compare_with_one_neighbour() {
        // b becomes failing: it was first, it stays first.
        let mut first_changes = order(&["b", "c"]);
        let previous = row("b", Severity::Healthy);
        let failing = row("b", Severity::Failing);
        first_changes.note_upsert(Some(&previous), &failing, true, SortSpec::default());
        assert_eq!(names(&first_changes), Some(vec!["b".into(), "c".into()]));

        // c becomes failing: it was last, it would now sort first.
        let mut last_changes = order(&["b", "c"]);
        let previous = row("c", Severity::Healthy);
        let failing = row("c", Severity::Failing);
        last_changes.note_upsert(Some(&previous), &failing, true, SortSpec::default());
        assert_eq!(names(&last_changes), None);
    }

    #[test]
    fn rows_that_appear_or_disappear_mark_the_order_stale() {
        let healthy = row("b", Severity::Healthy);
        let mut appears = order(&["a", "c"]);
        appears.note_upsert(None, &healthy, true, SortSpec::default());
        assert_eq!(names(&appears), None);

        let mut disappears = order(&["a", "b", "c"]);
        disappears.note_upsert(Some(&healthy), &healthy, false, SortSpec::default());
        assert_eq!(names(&disappears), None);

        let mut stays_hidden = order(&["a", "c"]);
        stays_hidden.note_upsert(None, &healthy, false, SortSpec::default());
        assert_eq!(names(&stays_hidden), Some(vec!["a".into(), "c".into()]));
    }

    #[test]
    fn a_stale_order_stays_stale() {
        let mut order: LiveOrder<PodRow> = LiveOrder::stale();
        let healthy = row("a", Severity::Healthy);
        order.note_upsert(Some(&healthy), &healthy, true, SortSpec::default());
        assert_eq!(names(&order), None);
    }
}
