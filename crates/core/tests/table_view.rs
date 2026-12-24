//! Published views: the UI slices its window from an immutable snapshot, commands carry
//! generations, a 50,000-row view builds fast, and a live update in place publishes a
//! view that shares its rows with the previous one.

mod common;
mod table_support;

use std::time::{Duration, Instant};

use kd_api::rows::{PodRow, ReadyCount, Severity};
use kd_api::view::{ListView, TableId};
use kd_api::{Command, CommandMessage, Generation, Kind, ObjectKey, TableSnapshot, ViewCell};
use kd_core::table::{CommandOutcome, Table};
use table_support::{label, labels, pod_key, pods_table};

/// Generous bound for a debug build on a loaded machine.
const VIEW_BUILD_BOUND: Duration = Duration::from_secs(5);

fn message(context_gen: u64, view_gen: u64, body: Command) -> CommandMessage {
    CommandMessage {
        generation: Generation {
            context_gen,
            view_gen,
        },
        body,
    }
}

#[test]
fn published_view_is_sliced_by_the_ui() {
    let mut pods = pods_table("table/pods.state.yaml");
    let cell: ViewCell<PodRow> = ViewCell::new(TableId::Pods);
    let ui_side = cell.clone();
    cell.publish(pods.snapshot(1, 1));
    let view = ui_side.load();
    assert_eq!(view.row_count(), 9);
    let window: Vec<String> = view.window(2, 3).map(|row| label(&row.key)).collect();
    assert_eq!(
        window,
        ["lab/legacy-0", "payments/api-1", "staging/gateway-0"]
    );
}

#[test]
fn a_loaded_view_never_changes_under_the_ui() {
    let mut pods = pods_table("table/pods.state.yaml");
    let cell: ViewCell<PodRow> = ViewCell::new(TableId::Pods);
    cell.publish(pods.snapshot(1, 1));
    let kept = cell.load();
    pods.remove(&pod_key("default/web-7f9"));
    cell.publish(pods.snapshot(1, 2));
    assert_eq!(kept.row_count(), 9);
    assert_eq!(kept.view_gen, 1);
    assert_eq!(cell.load().row_count(), 8);
}

#[test]
fn interleaved_commands_and_deltas_never_apply_a_stale_command() {
    let mut pods = pods_table("table/pods.state.yaml");
    let cell: ViewCell<PodRow> = ViewCell::new(TableId::Pods);
    let context_gen = 2;
    let mut view_gen = 0;
    let mut publish = |pods: &mut Table<PodRow>| {
        view_gen += 1;
        cell.publish(pods.snapshot(context_gen, view_gen));
        view_gen
    };
    let published = publish(&mut pods);

    let select = Command::Select {
        table: TableId::Pods,
        key: Some(pod_key("payments/api-0")),
    };
    let filter = Command::SetFilter {
        table: TableId::Pods,
        text: "payments".to_string(),
        words: Default::default(),
    };
    // Commands from the previous context are ignored, whatever their view.
    for stale in [
        message(1, published, select.clone()),
        message(1, 0, filter.clone()),
    ] {
        assert_eq!(
            pods.handle_command(&stale, context_gen, published),
            CommandOutcome::Stale
        );
    }
    assert_eq!(pods.selected(), None);
    assert_eq!(pods.filter(), "");

    // A delta arrives, then a command made on the older view still applies.
    pods.remove(&pod_key("lab/legacy-0"));
    let newer = publish(&mut pods);
    assert_eq!(
        pods.handle_command(&message(context_gen, published, select), context_gen, newer),
        CommandOutcome::Applied
    );
    assert_eq!(pods.selected(), Some(&pod_key("payments/api-0")));
    // A command that claims a view never published is ignored.
    assert_eq!(
        pods.handle_command(&message(context_gen, newer + 1, filter), context_gen, newer),
        CommandOutcome::Stale
    );
    let last = publish(&mut pods);
    let view = cell.load();
    assert_eq!(view.view_gen, last);
    assert_eq!(view.context_gen, context_gen);
    assert!(view.frozen);
    assert_eq!(view.filter, "");
}

#[test]
fn reorder_command_applies_the_pending_updates() {
    let mut pods = pods_table("table/pods.state.yaml");
    let scrolled = Command::ScrollStateChanged {
        table: TableId::Pods,
        scrolled: true,
    };
    assert_eq!(pods.apply_command(&scrolled), CommandOutcome::Applied);
    let reorder = Command::Reorder {
        table: TableId::Pods,
    };
    assert_eq!(pods.apply_command(&reorder), CommandOutcome::Unchanged);
    pods.remove(&pod_key("default/web-7f9"));
    assert_eq!(pods.snapshot(1, 1).pending_updates, 1);
    assert_eq!(pods.apply_command(&reorder), CommandOutcome::Applied);
    let view = pods.snapshot(1, 2);
    assert_eq!(view.pending_updates, 0);
    assert_eq!(view.row_count(), 8);
}

/// 50,000 Pod rows over 50 namespaces, with every severity.
fn many_rows(count: u32) -> Vec<PodRow> {
    let severities = [
        Severity::Healthy,
        Severity::Unknown,
        Severity::Progressing,
        Severity::Warning,
        Severity::Failing,
    ];
    (0..count)
        .map(|index| {
            let namespace = format!("namespace-{:02}", index % 50);
            let name = format!("pod-{index:05}");
            let severity = severities[(index % 5) as usize];
            PodRow {
                key: ObjectKey::namespaced(Kind::Pod, &namespace, &name),
                ready: ReadyCount {
                    ready: index % 2,
                    total: 1,
                },
                status: format!("{severity:?}"),
                severity,
                restarts: index % 7,
                last_restart_at: None,
                node: Some(format!("node-{}", index % 20)),
                created_at: i64::from(index),
                labels: Default::default(),
                meters: Default::default(),
                deleted: false,
            }
        })
        .collect()
}

fn filled_table(rows: Vec<PodRow>) -> Table<PodRow> {
    let mut pods = Table::new(TableId::Pods);
    for row in rows {
        pods.upsert(row);
    }
    pods
}

#[test]
fn fifty_thousand_row_view_builds_fast() {
    let mut pods = filled_table(many_rows(50_000));

    let started = Instant::now();
    let view = pods.snapshot(1, 1);
    let live_build = started.elapsed();
    assert_eq!(view.row_count(), 50_000);
    assert_eq!(view.rows.get(0).expect("first").severity, Severity::Failing);
    assert!(live_build < VIEW_BUILD_BOUND, "live view: {live_build:?}");

    let started = Instant::now();
    pods.set_filter("namespace-07");
    let filtered = pods.snapshot(1, 2);
    let filtered_build = started.elapsed();
    assert_eq!(filtered.row_count(), 1_000);
    assert!(
        filtered_build < VIEW_BUILD_BOUND,
        "filtered view: {filtered_build:?}"
    );

    pods.set_filter("");
    pods.select(Some(view.rows.get(100).expect("row 100").key.clone()));
    let started = Instant::now();
    let frozen = pods.snapshot(1, 3);
    let frozen_build = started.elapsed();
    assert!(frozen.frozen);
    assert!(
        frozen_build < VIEW_BUILD_BOUND,
        "frozen view: {frozen_build:?}"
    );
    assert_eq!(frozen.window(49_990, 50).count(), 10);
}

/// Switching the saved view of a 50,000-row table is a filter change of the core: the
/// counts of every view are already known (kept row by row), the new view is sorted
/// once. The bound is the CI-safe one of the other views (a debug build on a loaded
/// machine); the release timings are printed by `bench_fifty_thousand_row_view`.
#[test]
fn switching_a_saved_view_at_fifty_thousand_rows_builds_fast() {
    let mut pods = filled_table(many_rows(50_000));
    let first = pods.snapshot(1, 1);
    // `many_rows`: one row in five is failing, six in seven restarted.
    assert_eq!(first.view_counts.get(ListView::All), 50_000);
    assert_eq!(first.view_counts.get(ListView::Failing), 10_000);
    assert_eq!(first.view_counts.get(ListView::Restarting), 42_857);
    for (view_gen, view) in [
        ListView::Failing,
        ListView::Restarting,
        ListView::Pending,
        ListView::All,
    ]
    .into_iter()
    .enumerate()
    {
        let started = Instant::now();
        assert!(pods.set_view(view));
        let shown = pods.snapshot(1, view_gen as u64 + 2);
        let elapsed = started.elapsed();
        assert_eq!(
            shown.row_count() as u32,
            first.view_counts.get(view),
            "{view:?}"
        );
        assert_eq!(shown.view_counts, first.view_counts, "the counts stay");
        assert!(elapsed < VIEW_BUILD_BOUND, "{view:?}: {elapsed:?}");
    }
}

/// Positions of the 200 rows changed by the tests below: one every 250 rows.
fn changed_positions() -> impl Iterator<Item = usize> {
    (0..50_000).step_by(250)
}

/// Gives one more restart to the row of `key`. The default sort ignores restarts, so
/// the row keeps its place.
fn restart(pods: &mut Table<PodRow>, key: &ObjectKey) -> bool {
    let mut row = pods.get(key).expect("row present").clone();
    row.restarts += 1;
    pods.upsert(row)
}

/// The key of the row at `position` of a view.
fn key_at(view: &TableSnapshot<PodRow>, position: usize) -> ObjectKey {
    view.rows.get(position).expect("row in view").key.clone()
}

#[test]
fn live_updates_in_place_share_the_previous_view() {
    let mut pods = filled_table(many_rows(50_000));
    let first = pods.snapshot(1, 1);

    let started = Instant::now();
    let mut last = None;
    for (step, position) in changed_positions().enumerate() {
        assert!(restart(&mut pods, &key_at(&first, position)));
        last = Some(pods.snapshot(1, step as u64 + 2));
    }
    let elapsed = started.elapsed();
    let last = last.expect("200 views");
    assert!(
        elapsed < VIEW_BUILD_BOUND,
        "200 updates, one view each: {elapsed:?}"
    );

    // Same order, the changed rows updated in place.
    assert_eq!(labels(&last), labels(&first));
    let restarts_at =
        |view: &TableSnapshot<PodRow>, position| view.rows.get(position).expect("row").restarts;
    assert_eq!(restarts_at(&last, 250), restarts_at(&first, 250) + 1);
    // An unchanged row is the same allocation in both views: nothing was copied.
    let unchanged_first = first.rows.get(251).expect("row 251");
    let unchanged_last = last.rows.get(251).expect("row 251");
    assert!(std::ptr::eq(unchanged_first, unchanged_last));
}

/// Timing of the view build; run with
/// `cargo test -p kd-core --release --test table_view -- --ignored --nocapture`.
///
/// The "coalesced" line is a burst of watch events (200 deltas) published once every
/// `table::PUBLISH_INTERVAL_MS` (50 ms): 10 deltas per view.
#[test]
#[ignore = "benchmark: prints timings, no assertion on speed"]
fn bench_fifty_thousand_row_view() {
    let rows = many_rows(50_100);
    let (initial, extra) = rows.split_at(50_000);
    let started = Instant::now();
    let mut pods = filled_table(initial.to_vec());
    println!("fill 50,000 rows: {:?}", started.elapsed());

    let started = Instant::now();
    let first = pods.snapshot(1, 0);
    println!("live: first view (sorted): {:?}", started.elapsed());
    let mut view_gen = 1;

    let started = Instant::now();
    for position in changed_positions() {
        restart(&mut pods, &key_at(&first, position));
        view_gen += 1;
        assert_eq!(pods.snapshot(1, view_gen).row_count(), 50_000);
    }
    println!(
        "live: 200 updates in place, one view each: {:?}",
        started.elapsed()
    );

    let rounds: u32 = 20;
    let started = Instant::now();
    for row in &extra[..rounds as usize] {
        pods.upsert(row.clone());
        view_gen += 1;
        pods.snapshot(1, view_gen);
    }
    println!(
        "live: one insertion, one view (sorted again): {:?} per view",
        started.elapsed() / rounds
    );

    let started = Instant::now();
    let mut insertions = extra[rounds as usize..].iter();
    for (step, position) in changed_positions().enumerate() {
        let key = key_at(&first, position + 1);
        match step % 10 {
            0 => {
                pods.upsert(insertions.next().expect("extra row").clone());
            }
            5 => {
                pods.remove(&key);
            }
            _ => {
                restart(&mut pods, &key);
            }
        }
        if step % 10 == 9 {
            view_gen += 1;
            assert_eq!(pods.snapshot(1, view_gen).row_count(), 50_020);
        }
    }
    println!(
        "live, coalesced: 200 deltas (20 insertions, 20 removals, 160 updates), \
         one view per 10 deltas: {:?}",
        started.elapsed()
    );

    pods.set_scrolled(true);
    let started = Instant::now();
    for position in changed_positions() {
        restart(&mut pods, &key_at(&first, position + 2));
        view_gen += 1;
        assert_eq!(pods.snapshot(1, view_gen).row_count(), 50_020);
    }
    println!(
        "frozen: 200 updates, one view each: {:?}",
        started.elapsed()
    );

    // Saved views: the counts of every view come with each view (kept row by row);
    // switching a view sorts the rows of the new view once.
    pods.set_scrolled(false);
    view_gen += 1;
    pods.snapshot(1, view_gen);
    for view in [
        ListView::Failing,
        ListView::Restarting,
        ListView::Pending,
        ListView::All,
    ] {
        let started = Instant::now();
        pods.set_view(view);
        view_gen += 1;
        let shown = pods.snapshot(1, view_gen);
        println!(
            "view {view:?}: {} rows shown, switched in {:?}",
            shown.row_count(),
            started.elapsed()
        );
    }
    let started = Instant::now();
    for position in changed_positions() {
        restart(&mut pods, &key_at(&first, position + 3));
        view_gen += 1;
        pods.snapshot(1, view_gen);
    }
    println!(
        "live, with the view counts: 200 updates in place, one view each: {:?}",
        started.elapsed()
    );
}
