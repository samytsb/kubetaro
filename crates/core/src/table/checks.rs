//! The rows checked in a table, for a group action (V10).
//!
//! They live beside the rows, not in the UI: only the table sees the rows a filter hides,
//! the ones that go away and the ones that come back as another object. The host acts on
//! this very set, so it must never hold an object the user did not check.
//!
//! The keys stay when the filter, the view, the namespaces or the sort change. A key goes
//! away with its row ([`super::Table::remove`]), so a greyed row is never checked.
//!
//! The two numbers of the published view ([`TableChecks::hidden`],
//! [`TableChecks::all_shown`]) are counted at most once per snapshot, and only after a
//! change that can move them.

use kd_api::ObjectKey;
use kd_api::view::TableChecks;
use rpds::RedBlackTreeSetSync;

/// The checked keys of a table and the numbers of its next view.
#[derive(Debug, Clone, Default)]
pub struct Checks {
    /// What the next view shows. Its two numbers are right only when not `stale`.
    view: TableChecks,
    /// The numbers must be counted again.
    stale: bool,
    /// The keys come from the table of another scope of namespaces, and the first list of
    /// this one is not finished. They do not freeze the order yet: an empty order frozen
    /// before its rows arrive would keep them in the order of the answers.
    carried: bool,
}

impl Checks {
    /// The checks of the previous table of the same kind, for a table whose rows are not
    /// read yet.
    pub fn carried_over(self) -> Checks {
        Checks {
            carried: !self.is_empty(),
            stale: true,
            view: self.view,
        }
    }

    /// Whether nothing is checked.
    pub fn is_empty(&self) -> bool {
        self.view.keys.is_empty()
    }

    /// The checked keys, sorted.
    pub fn keys(&self) -> &RedBlackTreeSetSync<ObjectKey> {
        &self.view.keys
    }

    /// Whether the checks freeze the order.
    pub fn freeze(&self) -> bool {
        !self.is_empty() && !self.carried
    }

    /// Records the serial of a command. Returns whether it is newer than the ones seen:
    /// the view must then be published, or the UI would wait for a serial that never
    /// comes.
    pub fn note_serial(&mut self, serial: u64) -> bool {
        let newer = serial > self.view.serial;
        self.view.serial = self.view.serial.max(serial);
        newer
    }

    /// Checks a key. Returns whether it was not checked.
    pub fn insert(&mut self, key: &ObjectKey) -> bool {
        if self.view.keys.contains(key) {
            return false;
        }
        self.view.keys.insert_mut(key.clone());
        self.stale = true;
        true
    }

    /// Unchecks a key. Returns whether it was checked.
    pub fn remove(&mut self, key: &ObjectKey) -> bool {
        let removed = self.view.keys.remove_mut(key);
        self.stale |= removed;
        removed
    }

    /// Unchecks everything. Returns whether something was checked.
    pub fn clear(&mut self) -> bool {
        if self.is_empty() {
            return false;
        }
        self.view.keys = RedBlackTreeSetSync::new_sync();
        self.stale = true;
        true
    }

    /// The rows of the table are known, or the user changed the checks: they freeze the
    /// order from now on.
    pub fn settle(&mut self) {
        self.carried = false;
    }

    /// The rows shown changed: the numbers must be counted again.
    pub fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// The checks to publish. `shown_rows` is the number of rows shown and not deleted;
    /// `is_shown` says whether a checked key is one of them.
    pub fn publish(
        &mut self,
        shown_rows: usize,
        is_shown: impl Fn(&ObjectKey) -> bool,
    ) -> TableChecks {
        if self.stale {
            let checked = self.view.keys.size();
            let hidden = self.view.keys.iter().filter(|key| !is_shown(key)).count();
            self.view.hidden = u32::try_from(hidden).unwrap_or(u32::MAX);
            self.view.all_shown = shown_rows > 0 && checked - hidden == shown_rows;
            self.stale = false;
        }
        self.view.clone()
    }
}
