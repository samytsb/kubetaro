//! Frozen order under a burst of deltas with an active selection.

mod common;
mod table_support;

use kd_api::rows::{PodRow, Severity};
use kd_core::table::Table;
use table_support::{label, labels, pod_key, pods_table, shown};

const DEFAULT_ORDER: [&str; 9] = [
    "default/web-7f9",
    "payments/api-0",
    "lab/legacy-0",
    "payments/api-1",
    "staging/gateway-0",
    "batch/report-29",
    "kube-system/coredns-abc",
    "payments/worker-1",
    "staging/api-0",
];

fn row(table: &Table<PodRow>, label: &str) -> PodRow {
    table.get(&pod_key(label)).expect(label).clone()
}

fn crash_looping(mut row: PodRow) -> PodRow {
    row.status = "CrashLoopBackOff".to_string();
    row.severity = Severity::Failing;
    row
}

fn selected(table: &Table<PodRow>) -> Option<String> {
    table.selected().map(label)
}

#[test]
fn burst_of_deltas_with_a_selection_keeps_the_order() {
    let mut pods = pods_table("table/pods.state.yaml");
    assert_eq!(shown(&mut pods), DEFAULT_ORDER);
    assert!(pods.select(Some(pod_key("payments/api-1"))));
    assert!(pods.is_frozen());

    let mut now = 10_000;
    let mut note = |pods: &mut Table<PodRow>, changed: bool| {
        now += 5;
        pods.note_changes(u32::from(changed), now);
    };
    // staging/api-0 starts crash looping: it would sort first, it stays last.
    let changed = pods.upsert(crash_looping(row(&pods, "staging/api-0")));
    note(&mut pods, changed);
    // A new Pod goes to the end.
    let mut new_pod = crash_looping(row(&pods, "payments/api-0"));
    new_pod.key.name = "api-2".to_string();
    let changed = pods.upsert(new_pod);
    note(&mut pods, changed);
    // Deleted Pods stay greyed, the selected one included.
    let changed = pods.remove(&pod_key("lab/legacy-0"));
    note(&mut pods, changed);
    let changed = pods.remove(&pod_key("payments/api-1"));
    note(&mut pods, changed);
    // An update that changes nothing is not an update.
    let changed = pods.upsert(row(&pods, "payments/worker-1"));
    assert!(!changed);
    note(&mut pods, changed);
    // Many updates of one Pod count as one pending update.
    for restarts in 13..113 {
        let mut web = row(&pods, "default/web-7f9");
        web.restarts = restarts;
        let changed = pods.upsert(web);
        note(&mut pods, changed);
    }

    let view = pods.snapshot(1, 2);
    let mut expected: Vec<&str> = DEFAULT_ORDER.to_vec();
    expected.push("payments/api-2");
    assert_eq!(labels(&view), expected);
    assert!(view.frozen);
    assert_eq!(view.selected, Some(pod_key("payments/api-1")));
    assert_eq!(view.pending_updates, 5);
    assert!(
        !view.highlight_changes,
        "more than 20 changes in one second"
    );
    let deleted: Vec<String> = view
        .rows
        .iter()
        .filter(|row| row.deleted)
        .map(|row| label(&row.key))
        .collect();
    assert_eq!(deleted, ["lab/legacy-0", "payments/api-1"]);
    let last_old_row = view.rows.get(8).expect("row 8");
    assert_eq!(label(&last_old_row.key), "staging/api-0");
    assert_eq!(last_old_row.status, "CrashLoopBackOff");
    assert_eq!(view.rows.get(0).expect("row 0").restarts, 112);
    assert_eq!(view.unfiltered_count, 8, "greyed rows are not counted");
    assert_eq!(view.greyed, 2);

    // "R to reorder": greyed rows go away, the selection moves to the next row.
    assert!(pods.reorder());
    let view = pods.snapshot(1, 3);
    assert_eq!(
        labels(&view),
        [
            "default/web-7f9",
            "payments/api-0",
            "payments/api-2",
            "staging/api-0",
            "staging/gateway-0",
            "batch/report-29",
            "kube-system/coredns-abc",
            "payments/worker-1",
        ]
    );
    assert_eq!(selected(&pods).as_deref(), Some("staging/gateway-0"));
    assert_eq!(view.pending_updates, 0);
    assert!(view.frozen);
    assert!(view.rows.iter().all(|row| !row.deleted));
    assert_eq!(view.greyed, 0);

    // Highlighting comes back once the burst is over.
    pods.note_changes(0, now + 1_000);
    assert!(pods.snapshot(1, 4).highlight_changes);
}

#[test]
fn deleted_last_selected_row_selects_the_previous_row_on_reorder() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.select(Some(pod_key("staging/api-0")));
    pods.remove(&pod_key("staging/api-0"));
    assert_eq!(selected(&pods).as_deref(), Some("staging/api-0"));
    pods.reorder();
    assert_eq!(selected(&pods).as_deref(), Some("payments/worker-1"));
}

#[test]
fn filter_change_while_frozen_reorders_and_moves_the_selection() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.select(Some(pod_key("payments/api-0")));
    pods.remove(&pod_key("default/web-7f9"));
    assert_eq!(pods.pending_updates(), 1);
    pods.set_filter("running");
    assert_eq!(
        shown(&mut pods),
        [
            "payments/api-1",
            "kube-system/coredns-abc",
            "payments/worker-1",
            "staging/api-0"
        ]
    );
    // api-0 is filtered out: the next row of the old order still shown is api-1.
    assert_eq!(selected(&pods).as_deref(), Some("payments/api-1"));
    assert_eq!(pods.pending_updates(), 0);
}

#[test]
fn rows_that_stop_matching_stay_until_reorder() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.set_filter("running");
    pods.select(Some(pod_key("kube-system/coredns-abc")));
    // api-1 no longer matches "running": it stays in place while frozen.
    pods.upsert(crash_looping(row(&pods, "payments/api-1")));
    // gateway-0 was hidden and now matches: it goes to the end.
    let mut gateway = row(&pods, "staging/gateway-0");
    gateway.status = "Running".to_string();
    gateway.severity = Severity::Healthy;
    pods.upsert(gateway);
    assert_eq!(
        shown(&mut pods),
        [
            "payments/api-1",
            "kube-system/coredns-abc",
            "payments/worker-1",
            "staging/api-0",
            "staging/gateway-0"
        ]
    );
    assert_eq!(pods.pending_updates(), 2);
    pods.reorder();
    assert_eq!(
        shown(&mut pods),
        [
            "kube-system/coredns-abc",
            "payments/worker-1",
            "staging/api-0",
            "staging/gateway-0"
        ]
    );
    assert_eq!(selected(&pods).as_deref(), Some("kube-system/coredns-abc"));
}

#[test]
fn pod_deleted_and_created_again_comes_back_in_place() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.set_scrolled(true);
    let api_0 = row(&pods, "payments/api-0");
    pods.remove(&api_0.key);
    let view = pods.snapshot(1, 2);
    assert!(view.rows.get(1).expect("row 1").deleted);
    pods.upsert(api_0);
    let view = pods.snapshot(1, 3);
    assert_eq!(labels(&view), DEFAULT_ORDER);
    assert!(!view.rows.get(1).expect("row 1").deleted);
}

#[test]
fn rows_hidden_by_the_filter_change_nothing_while_frozen() {
    let mut pods = pods_table("table/pods.state.yaml");
    pods.set_filter("payments");
    pods.set_scrolled(true);
    let before = shown(&mut pods);
    pods.remove(&pod_key("lab/legacy-0"));
    pods.upsert(crash_looping(row(&pods, "staging/api-0")));
    assert_eq!(shown(&mut pods), before);
    assert_eq!(pods.pending_updates(), 0);
}
