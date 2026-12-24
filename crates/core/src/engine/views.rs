//! Published table views.
//!
//! The engine applies each delta to its table at once, and publishes the immutable view
//! at most once per [`PUBLISH_INTERVAL_MS`] (a 50 ms debounce): a burst of
//! deltas costs one publish. A UI command is published at the next tick, without waiting
//! for the interval, so that the UI answers at once.

use std::collections::BTreeSet;

use kd_api::view::{SectionFreshness, TableId};
use kd_api::{Kind, ObjectKey, Scope, TableSnapshot, UnixMillis, ViewCell};

use crate::model::State;
use crate::table::{PUBLISH_INTERVAL_MS, Table, TableRow};

/// One table, the cell it is published in, and what changed since the last publish.
#[derive(Debug, Clone)]
pub(crate) struct PublishedTable<R: TableRow> {
    table: Table<R>,
    cell: ViewCell<R>,
    /// The kind of the rows, whose sources give the section headers.
    kind: Kind,
    /// Something changed since the last publish.
    dirty: bool,
    /// A UI command changed the table: publish without waiting for the interval.
    urgent: bool,
    /// Number of row changes since the last publish (highlight rule).
    changes: u32,
    /// Scopes whose deltas changed the table since the last publish.
    changed_scopes: BTreeSet<Scope>,
    last_published_at: Option<UnixMillis>,
}

impl<R: TableRow> PublishedTable<R> {
    /// An empty table of `kind` rows, published in `cell`.
    pub(crate) fn new(id: TableId, kind: Kind, cell: ViewCell<R>) -> Self {
        PublishedTable {
            table: Table::new(id),
            cell,
            kind,
            dirty: true,
            urgent: false,
            changes: 0,
            changed_scopes: BTreeSet::new(),
            last_published_at: None,
        }
    }

    /// The table, to apply a UI command.
    pub(crate) fn table_mut(&mut self) -> &mut Table<R> {
        &mut self.table
    }

    /// The checked rows in the order of the list, then the hidden ones by key.
    pub(crate) fn checked(&self) -> Vec<ObjectKey> {
        self.table.checked()
    }

    /// Unchecks these rows; the view is published at the next tick.
    pub(crate) fn uncheck(&mut self, keys: &[ObjectKey]) {
        if self.table.uncheck(keys) {
            self.note_command_change();
        }
    }

    /// Every row in key order, before the filter and the namespace of the UI (deleted
    /// rows kept greyed are not returned).
    pub(crate) fn rows(&self) -> impl Iterator<Item = &R> {
        self.table.rows_by_key()
    }

    /// Inserts or replaces a row changed by a delta of `scope`. `replaced`: the row is
    /// another object than the one held under this name (another uid). The user did not
    /// check this one, so the check goes away, even when both rows look the same.
    pub(crate) fn upsert(&mut self, row: R, scope: &Scope, replaced: bool) -> bool {
        let unchecked = replaced && self.table.uncheck(std::slice::from_ref(row.key()));
        let changed = self.table.upsert(row) || unchecked;
        if changed {
            self.note_change(scope);
        }
        changed
    }

    /// Changes the row of `key` in place, for a number the object does not hold (what it
    /// uses): published like a delta, but counted neither as an update nor for the
    /// highlight rule.
    pub(crate) fn refresh(&mut self, key: &ObjectKey, change: impl FnOnce(&mut R)) {
        self.dirty |= self.table.refresh(key, change);
    }

    /// Removes the row of `key`, deleted by a delta of `scope`.
    pub(crate) fn remove(&mut self, key: &ObjectKey, scope: &Scope) -> bool {
        let changed = self.table.remove(key);
        if changed {
            self.note_change(scope);
        }
        changed
    }

    /// Records that the sources of `scope` changed (freshness, undecoded records).
    pub(crate) fn note_source_change(&mut self, scope: &Scope) {
        self.dirty = true;
        self.changed_scopes.insert(scope.clone());
    }

    /// Records that a UI command changed the table.
    pub(crate) fn note_command_change(&mut self) {
        self.dirty = true;
        self.urgent = true;
    }

    /// Whether the table should be published at `now` (`force` ignores the interval).
    pub(crate) fn is_due(&self, now: UnixMillis, force: bool) -> bool {
        let interval_elapsed = self
            .last_published_at
            .is_none_or(|last| now - last >= PUBLISH_INTERVAL_MS);
        self.dirty && (force || self.urgent || interval_elapsed)
    }

    /// Publishes the view with these generations; returns the scopes it carries changes
    /// of (the whole kind when only a command changed it).
    pub(crate) fn publish(
        &mut self,
        state: &State,
        context_gen: u64,
        view_gen: u64,
        now: UnixMillis,
    ) -> BTreeSet<Scope> {
        self.table.note_changes(self.changes, now);
        self.table.set_sections(sections_for(state, self.kind));
        let snapshot: TableSnapshot<R> = self.table.snapshot(context_gen, view_gen);
        self.cell.publish(snapshot);
        self.dirty = false;
        self.urgent = false;
        self.changes = 0;
        self.last_published_at = Some(now);
        let mut scopes = std::mem::take(&mut self.changed_scopes);
        if scopes.is_empty() {
            scopes.insert(Scope {
                kind: self.kind,
                namespace: None,
            });
        }
        scopes
    }

    fn note_change(&mut self, scope: &Scope) {
        self.dirty = true;
        self.changes = self.changes.saturating_add(1);
        self.changed_scopes.insert(scope.clone());
    }
}

/// The section headers of a table of `kind` rows: one per source scope of that kind that
/// has a freshness or undecoded records, in scope order.
pub(crate) fn sections_for(state: &State, kind: Kind) -> Vec<SectionFreshness> {
    let scopes: BTreeSet<&Scope> = state
        .freshness
        .keys()
        .chain(state.undecoded.keys())
        .filter(|scope| scope.kind == kind)
        .collect();
    scopes
        .into_iter()
        .map(|scope| SectionFreshness {
            kind,
            namespace: scope.namespace.clone(),
            freshness: section_freshness(state, scope),
            undecoded: undecoded_in(state, scope),
        })
        .collect()
}

/// The freshness of a section: its own scope, else the cluster-wide source.
fn section_freshness(state: &State, scope: &Scope) -> kd_api::Freshness {
    state.freshness_for(scope.kind, scope.namespace.as_deref())
}

/// Number of undecoded objects recorded under exactly this scope.
fn undecoded_in(state: &State, scope: &Scope) -> u32 {
    let count = state.undecoded.get(scope).map_or(0, Vec::len);
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use kd_api::Freshness;

    use super::*;

    #[test]
    fn sections_list_each_source_scope_of_the_kind() {
        let mut state = State::new();
        state.set_freshness(
            Scope {
                kind: Kind::Pod,
                namespace: None,
            },
            Freshness::Live,
        );
        state.set_freshness(
            Scope {
                kind: Kind::Secret,
                namespace: Some("payments".to_string()),
            },
            Freshness::Live,
        );
        let sections = sections_for(&state, Kind::Pod);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].namespace, None);
        assert_eq!(sections[0].freshness, Freshness::Live);
    }
}
