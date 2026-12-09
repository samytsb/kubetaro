//! The [`TableRow`] trait: what a table needs from a row to filter and sort it.
//!
//! Filter rule: a case-insensitive substring search on
//! the name, the namespace and the status of the row. The ExternalSecrets table matches
//! its sync state instead of a status, through catalog-free state names
//! ([`eso_state_name`]): the core never produces user-facing text.

use std::cmp::Ordering;

use kd_api::rows::{EsoSyncState, ExternalSecretRow, PodRow, ReadyCount, Severity};
use kd_api::view::{HasKey, ListView, SortColumn, SortDirection, SortSpec, ViewMarks};

/// A row type a [`super::Table`] can hold.
///
/// `PartialEq` lets the table ignore an update that changes nothing.
pub trait TableRow: Clone + PartialEq + HasKey {
    /// Severity, for the default sort.
    fn severity(&self) -> Severity;

    /// Whether the row matches a filter already lowercased (an empty filter matches
    /// every row).
    fn matches_filter(&self, lowercase_filter: &str) -> bool;

    /// Compares two rows on one column, in ascending order. Columns the row does not
    /// show compare as equal. Ties are broken by the caller with namespace then name.
    fn compare_by(&self, other: &Self, column: SortColumn) -> Ordering;

    /// Marks the row as deleted (it stays greyed in a frozen order).
    fn mark_deleted(&mut self);

    /// The saved views the row belongs to (besides "All"), from what the row holds.
    fn view_marks(&self) -> ViewMarks;
}

impl TableRow for PodRow {
    fn severity(&self) -> Severity {
        self.severity
    }

    fn matches_filter(&self, lowercase_filter: &str) -> bool {
        key_matches(self, lowercase_filter)
            || contains_ignoring_case(&self.status, lowercase_filter)
    }

    fn compare_by(&self, other: &Self, column: SortColumn) -> Ordering {
        match column {
            SortColumn::Severity => self.severity.cmp(&other.severity),
            SortColumn::Name => self.key.name.cmp(&other.key.name),
            SortColumn::Namespace => self.key.namespace.cmp(&other.key.namespace),
            SortColumn::Ready => compare_ready(self.ready, other.ready),
            SortColumn::Status => self.status.cmp(&other.status),
            SortColumn::Restarts => self.restarts.cmp(&other.restarts),
            SortColumn::Node => self.node.cmp(&other.node),
            // The column shows an age: the most recent creation has the smallest age.
            SortColumn::Age => other.created_at.cmp(&self.created_at),
            SortColumn::Store
            | SortColumn::State
            | SortColumn::LastSuccess
            | SortColumn::Cell(_) => Ordering::Equal,
        }
    }

    fn mark_deleted(&mut self) {
        self.deleted = true;
    }

    fn view_marks(&self) -> ViewMarks {
        let failing = self.severity == Severity::Failing;
        ViewMarks::NONE
            .with_if(ListView::Failing, failing)
            .with_if(
                ListView::Pending,
                !failing && is_pending_status(&self.status),
            )
            .with_if(ListView::Restarting, self.restarts > 0)
    }
}

/// Whether a Pod status of `kubectl get pods` says the Pod is starting: `Pending`,
/// `ContainerCreating`, `PodInitializing`, or an init container running (`Init:0/2`).
/// A failing init container (`Init:CrashLoopBackOff`) is failing first.
pub fn is_pending_status(status: &str) -> bool {
    matches!(status, "Pending" | "ContainerCreating" | "PodInitializing")
        || status
            .strip_prefix("Init:")
            .is_some_and(|rest| rest.split_once('/').is_some())
}

impl TableRow for ExternalSecretRow {
    fn severity(&self) -> Severity {
        self.severity
    }

    fn matches_filter(&self, lowercase_filter: &str) -> bool {
        key_matches(self, lowercase_filter)
            || contains_ignoring_case(eso_state_name(self.state), lowercase_filter)
    }

    fn compare_by(&self, other: &Self, column: SortColumn) -> Ordering {
        match column {
            SortColumn::Severity => self.severity.cmp(&other.severity),
            SortColumn::Name => self.key.name.cmp(&other.key.name),
            SortColumn::Namespace => self.key.namespace.cmp(&other.key.namespace),
            SortColumn::Store => compare_store(self, other),
            SortColumn::State => state_rank(self.state).cmp(&state_rank(other.state)),
            // The column shows an age: the most recent success has the smallest age,
            // and "never" (`None`) is older than any success.
            SortColumn::LastSuccess => other.last_success_at.cmp(&self.last_success_at),
            SortColumn::Ready
            | SortColumn::Status
            | SortColumn::Restarts
            | SortColumn::Node
            | SortColumn::Age
            | SortColumn::Cell(_) => Ordering::Equal,
        }
    }

    fn mark_deleted(&mut self) {
        self.deleted = true;
    }

    fn view_marks(&self) -> ViewMarks {
        ViewMarks::NONE
            .with_if(ListView::Failing, self.state == EsoSyncState::Failing)
            .with_if(ListView::Late, self.state == EsoSyncState::Late)
    }
}

/// The catalog-free name of a sync state, matched by the filter of the ExternalSecrets
/// table. It is the serde form of [`EsoSyncState`].
pub fn eso_state_name(state: EsoSyncState) -> &'static str {
    match state {
        EsoSyncState::Failing => "failing",
        EsoSyncState::Late => "late",
        EsoSyncState::Synced => "synced",
        EsoSyncState::Unknown => "unknown",
    }
}

/// Compares two rows for display: the sort column in the sort direction, then
/// namespace and name, always ascending.
pub fn compare_rows<R: TableRow>(first: &R, second: &R, sort: SortSpec) -> Ordering {
    let by_column = first.compare_by(second, sort.column);
    let directed = match sort.direction {
        SortDirection::Ascending => by_column,
        SortDirection::Descending => by_column.reverse(),
    };
    // Keys of one table share their kind, so the key order is namespace then name.
    directed.then_with(|| first.key().cmp(second.key()))
}

/// Whether `text` contains `lowercase_filter`, ignoring case.
///
/// Kubernetes names are ASCII, so the common case compares bytes without allocating.
/// Other text is lowercased first (full Unicode lowercasing with `str::to_lowercase`, no
/// accent folding); the filter must already be lowercased the same way.
pub fn contains_ignoring_case(text: &str, lowercase_filter: &str) -> bool {
    if lowercase_filter.is_empty() {
        return true;
    }
    if text.is_ascii() {
        // The lowercase form of ASCII text is ASCII: a non-ASCII filter cannot match.
        return lowercase_filter.is_ascii()
            && contains_ascii_ignoring_case(text.as_bytes(), lowercase_filter.as_bytes());
    }
    text.to_lowercase().contains(lowercase_filter)
}

/// Byte search for an ASCII `needle` (not empty) in an ASCII `haystack`, ignoring case.
fn contains_ascii_ignoring_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

/// Whether the name or the namespace of a row matches the filter.
fn key_matches<R: HasKey>(row: &R, lowercase_filter: &str) -> bool {
    let key = row.key();
    let namespace_matches = key
        .namespace
        .as_deref()
        .is_some_and(|namespace| contains_ignoring_case(namespace, lowercase_filter));
    namespace_matches || contains_ignoring_case(&key.name, lowercase_filter)
}

/// Compares ready counts by their ratio (`0/3` before `1/2` before `2/2`).
/// A count with no container (`0/0`) counts as nothing ready.
fn compare_ready(first: ReadyCount, second: ReadyCount) -> Ordering {
    let (first_ready, first_total) = ratio_parts(first);
    let (second_ready, second_total) = ratio_parts(second);
    // a/b < c/d  <=>  a*d < c*b, with b and d positive.
    (first_ready * second_total).cmp(&(second_ready * first_total))
}

/// Numerator and positive denominator of a ready ratio, widened to avoid overflow.
fn ratio_parts(count: ReadyCount) -> (u64, u64) {
    if count.total == 0 {
        (0, 1)
    } else {
        (u64::from(count.ready), u64::from(count.total))
    }
}

/// Compares the stores of two ExternalSecret rows: name, then kind.
fn compare_store(first: &ExternalSecretRow, second: &ExternalSecretRow) -> Ordering {
    first
        .store
        .name
        .cmp(&second.store.name)
        .then_with(|| first.store.kind.cmp(&second.store.kind))
}

/// Order of the sync states in the State column, from the best to the worst.
fn state_rank(state: EsoSyncState) -> u8 {
    match state {
        EsoSyncState::Synced => 0,
        EsoSyncState::Unknown => 1,
        EsoSyncState::Late => 2,
        EsoSyncState::Failing => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_search_ignores_case() {
        assert!(contains_ignoring_case("CrashLoopBackOff", "crash"));
        assert!(contains_ignoring_case("CrashLoopBackOff", "loopback"));
        assert!(!contains_ignoring_case("Running", "crash"));
        assert!(contains_ignoring_case("anything", ""));
        assert!(!contains_ignoring_case("ab", "abc"));
    }

    #[test]
    fn unicode_search_lowercases_the_text() {
        assert!(contains_ignoring_case("ÉchecDémarrage", "échec"));
        assert!(contains_ignoring_case(
            "ÉchecDémarrage",
            &"DÉMARRAGE".to_lowercase()
        ));
        assert!(!contains_ignoring_case("ÉchecDémarrage", "echec"));
        assert!(!contains_ignoring_case("payments", "ü"));
    }

    #[test]
    fn ready_ratio_order() {
        let count = |ready, total| ReadyCount { ready, total };
        assert_eq!(compare_ready(count(0, 3), count(1, 2)), Ordering::Less);
        assert_eq!(compare_ready(count(1, 1), count(2, 2)), Ordering::Equal);
        assert_eq!(compare_ready(count(0, 0), count(0, 1)), Ordering::Equal);
        assert_eq!(compare_ready(count(2, 2), count(1, 2)), Ordering::Greater);
    }
}
