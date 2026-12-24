//! The live order a table keeps between snapshots (rows updated in place, sorted again
//! only when needed) always shows what a full sort shows, whatever the sequence of
//! upserts, removals, filter and sort changes, freezes and snapshots.

mod common;

use std::collections::BTreeMap;

use kd_api::rows::{PodRow, ReadyCount, Severity};
use kd_api::search::SearchQuery;
use kd_api::view::{SortColumn, SortDirection, SortSpec, TableId};
use kd_api::{Kind, ObjectKey};
use kd_core::table::{Table, TableRow, compare_rows};
use proptest::prelude::*;

const SEVERITIES: [Severity; 5] = [
    Severity::Healthy,
    Severity::Unknown,
    Severity::Progressing,
    Severity::Warning,
    Severity::Failing,
];

const STATUSES: [&str; 4] = ["Running", "CrashLoopBackOff", "Pending", "Completed"];

/// Filters that match no row, some rows by name, namespace or status, or every row.
const FILTERS: [&str; 6] = ["", "pod-1", "beta", "RUNNING", "crash", "nothing"];

const SORTS: [SortSpec; 5] = [
    SortSpec {
        column: SortColumn::Severity,
        direction: SortDirection::Descending,
    },
    SortSpec {
        column: SortColumn::Name,
        direction: SortDirection::Ascending,
    },
    SortSpec {
        column: SortColumn::Restarts,
        direction: SortDirection::Descending,
    },
    SortSpec {
        column: SortColumn::Status,
        direction: SortDirection::Ascending,
    },
    SortSpec {
        column: SortColumn::Ready,
        direction: SortDirection::Ascending,
    },
];

/// Number of distinct Pods the scenarios use.
const POD_COUNT: u8 = 8;

/// One step of a generated scenario.
#[derive(Debug, Clone)]
enum Step {
    /// Inserts or replaces the row of one Pod (indexes into the constants above).
    Upsert {
        pod: u8,
        severity: usize,
        status: usize,
        restarts: u32,
    },
    /// Removes the row of one Pod.
    Remove { pod: u8 },
    /// Sets the filter to `FILTERS[index]`.
    SetFilter(usize),
    /// Sets the sort to `SORTS[index]`.
    SetSort(usize),
    /// Scrolls the table (freezes it) or scrolls back to the top.
    SetScrolled(bool),
    /// Takes a snapshot and checks it when the order is live.
    Snapshot,
}

fn step_strategy() -> impl Strategy<Value = Step> {
    let upsert = (
        0..POD_COUNT,
        0..SEVERITIES.len(),
        0..STATUSES.len(),
        0..4u32,
    )
        .prop_map(|(pod, severity, status, restarts)| Step::Upsert {
            pod,
            severity,
            status,
            restarts,
        });
    prop_oneof![
        8 => upsert,
        2 => (0..POD_COUNT).prop_map(|pod| Step::Remove { pod }),
        1 => (0..FILTERS.len()).prop_map(Step::SetFilter),
        1 => (0..SORTS.len()).prop_map(Step::SetSort),
        1 => any::<bool>().prop_map(Step::SetScrolled),
        4 => Just(Step::Snapshot),
    ]
}

fn pod_key(pod: u8) -> ObjectKey {
    let namespace = if pod.is_multiple_of(2) {
        "alpha"
    } else {
        "beta"
    };
    ObjectKey::namespaced(Kind::Pod, namespace, &format!("pod-{pod}"))
}

fn pod_row(pod: u8, severity: usize, status: usize, restarts: u32) -> PodRow {
    PodRow {
        key: pod_key(pod),
        ready: ReadyCount {
            ready: restarts % 2,
            total: 1,
        },
        status: STATUSES[status].to_string(),
        severity: SEVERITIES[severity],
        restarts,
        last_restart_at: None,
        node: None,
        created_at: i64::from(pod),
        labels: Default::default(),
        meters: Default::default(),
        deleted: false,
    }
}

/// What a live table must show: the rows that match the filter, sorted from scratch.
fn fully_sorted(rows: &BTreeMap<ObjectKey, PodRow>, filter: &str, sort: SortSpec) -> Vec<PodRow> {
    let query = SearchQuery::parse(filter);
    let mut expected: Vec<PodRow> = rows
        .values()
        .filter(|row| row.matches_filter(&query))
        .cloned()
        .collect();
    expected.sort_by(|first, second| compare_rows(first, second, sort));
    expected
}

proptest! {
    #[test]
    fn live_order_always_matches_a_full_sort(
        steps in prop::collection::vec(step_strategy(), 1..80),
    ) {
        let mut pods = Table::new(TableId::Pods);
        let mut current_rows: BTreeMap<ObjectKey, PodRow> = BTreeMap::new();
        let mut view_gen = 0;
        for step in steps.into_iter().chain([Step::SetScrolled(false), Step::Snapshot]) {
            match step {
                Step::Upsert { pod, severity, status, restarts } => {
                    let row = pod_row(pod, severity, status, restarts);
                    current_rows.insert(row.key.clone(), row.clone());
                    pods.upsert(row);
                }
                Step::Remove { pod } => {
                    current_rows.remove(&pod_key(pod));
                    pods.remove(&pod_key(pod));
                }
                Step::SetFilter(index) => {
                    pods.set_filter(FILTERS[index]);
                }
                Step::SetSort(index) => {
                    pods.set_sort(SORTS[index]);
                }
                Step::SetScrolled(scrolled) => {
                    pods.set_scrolled(scrolled);
                }
                Step::Snapshot => {
                    view_gen += 1;
                    let view = pods.snapshot(1, view_gen);
                    if !view.frozen {
                        let shown: Vec<PodRow> = view.rows.iter().cloned().collect();
                        let expected = fully_sorted(&current_rows, pods.filter(), pods.sort());
                        prop_assert_eq!(shown, expected);
                    }
                }
            }
        }
    }
}
